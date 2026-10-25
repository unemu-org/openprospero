"""Two host peer processes driving the checked kernel through syscall RPC.

The kernel double and user buffers stay in the parent kernel broker. Peers
forward syscall arguments/results through pipes, just as a VM syscall crosses
an address-space boundary. This tests independent process drivers; actual
FreeBSD copyin/out, process exit and fatal wait status remain VM checks.
"""
import concurrent.futures
import ctypes as C
import multiprocessing
from multiprocessing.connection import wait
import threading


def peer(commands, kernel):
    while True:
        for source in wait([commands, kernel]):
            message = source.recv()
            if message is None:
                kernel.send(None)
                commands.send(None)
                return
            if source is commands:
                kernel.send(message)
            else:
                ident, got, result, expected = message
                commands.send((ident, got, result, got == expected))


class Peers:
    def __init__(self, lib):
        ctx = multiprocessing.get_context('fork')
        self.lib = lib
        self.commands, self.backends, self.processes = [], [], []
        self.pending, self.locks, self.readers, self.brokers = [], [], [], []
        self.sequence = 0
        self.sequence_lock = threading.Lock()
        # Fork both peers before starting any broker threads.
        for _ in range(2):
            command, child_command = ctx.Pipe()
            backend, child_backend = ctx.Pipe()
            process = ctx.Process(target=peer, args=(child_command, child_backend))
            process.start()
            child_command.close()
            child_backend.close()
            self.commands.append(command)
            self.backends.append(backend)
            self.processes.append(process)
            self.pending.append({})
            self.locks.append(threading.Lock())
        self.workers = concurrent.futures.ThreadPoolExecutor(max_workers=16)
        for who in range(2):
            reader = threading.Thread(target=self.read, args=(who,))
            broker = threading.Thread(target=self.broker, args=(who,))
            reader.start()
            broker.start()
            self.readers.append(reader)
            self.brokers.append(broker)

    def read(self, who):
        while True:
            message = self.commands[who].recv()
            if message is None:
                return
            ident, got, result, valid = message
            with self.locks[who]:
                future = self.pending[who].pop(ident)
            future.set_result((got, result, valid))

    def broker(self, who):
        send_lock = threading.Lock()

        def syscall(message):
            ident, op, kid, arg, size, result, cookie, expected = message
            ptr = C.cast(result, C.POINTER(C.c_int32))
            got = self.lib.probe_cookie(who, op, kid, arg, size, ptr, cookie)
            with send_lock:
                self.backends[who].send((ident, got, ptr.contents.value, expected))

        while True:
            message = self.backends[who].recv()
            if message is None:
                return
            self.workers.submit(syscall, message)

    def call(self, who, op, kid, arg, size, result, cookie, expected):
        with self.sequence_lock:
            self.sequence += 1
            ident = self.sequence
        future = concurrent.futures.Future()
        with self.locks[who]:
            self.pending[who][ident] = future
            self.commands[who].send((ident, op, kid, arg, size, result, cookie, expected))
        got, value, valid = future.result(5)
        assert valid, (who, op, got, expected)
        return got

    def close(self):
        for connection in self.commands:
            connection.send(None)
        for process in self.processes:
            process.join(5)
            if process.is_alive():
                process.kill()
                process.join(5)
            assert process.exitcode == 0, process.exitcode
        for thread in self.readers + self.brokers:
            thread.join(5)
            assert not thread.is_alive()
        self.workers.shutdown(wait=True)
        for connection in self.commands + self.backends:
            connection.close()

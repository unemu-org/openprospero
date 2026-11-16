"""BSD-2-Clause. Host interpreter for the own C1 payload source subset.

No compiler, guest or native code execution. Unsupported syntax fails closed;
operands, constants, labels, repeat counts and branches all come from source.
This checks fixture arithmetic, not x86 decoding or translator conformance.
"""
import ast
import operator
import re


def expression(text, constants):
    def visit(node):
        if isinstance(node, ast.Constant) and type(node.value) is int:
            return node.value
        if isinstance(node, ast.Name):
            return constants[node.id]
        if isinstance(node, ast.BinOp) and type(node.op) in (ast.Add, ast.Mult):
            op = {ast.Add: operator.add, ast.Mult: operator.mul}[type(node.op)]
            return op(visit(node.left), visit(node.right))
        if isinstance(node, ast.Compare) and len(node.ops) == 1 and isinstance(node.ops[0], ast.Eq):
            return visit(node.left) == visit(node.comparators[0])
        if isinstance(node, ast.BoolOp) and isinstance(node.op, ast.Or):
            return any(visit(value) for value in node.values)
        raise ValueError(f"unsupported C1 expression: {text}")
    return visit(ast.parse(text.replace("||", " or "), mode="eval").body)


def payload_program(source, header, workload, n):
    constants = {name: int(value, 0) for name, value in
                 re.findall(r"^#define (C1_\w+) (0x[0-9a-fA-F]+|[0-9]+)$", header, re.M)}
    constants.update(C1_WORKLOAD=constants["C1_" + workload.upper()], C1_ITERATIONS=n)
    source = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
    payload = source.split("xlate_c1_payload:\n")[1].split(".size xlate_c1_payload")[0]
    lines, stack, active = [], [], True
    for line in map(str.strip, payload.splitlines()):
        if line.startswith("#if "):
            selected = bool(expression(line[4:], constants))
            stack.append((active, selected))
            active = active and selected
        elif line.startswith("#elif "):
            parent, taken = stack[-1]
            selected = not taken and bool(expression(line[6:], constants))
            stack[-1] = parent, taken or selected
            active = parent and selected
        elif line == "#else":
            parent, taken = stack[-1]
            active = parent and not taken
            stack[-1] = parent, True
        elif line == "#endif":
            active = stack.pop()[0]
        elif active and line:
            if line.startswith("#"):
                raise ValueError(f"unsupported C1 directive: {line}")
            lines.append(line)
    if stack:
        raise ValueError("unclosed C1 conditional")
    expanded = []
    while lines:
        line = lines.pop(0)
        if line.startswith(".rept "):
            end = lines.index(".endr")
            expanded.extend(lines[:end] * expression(line[6:], constants))
            del lines[:end + 1]
        else:
            expanded.append(line)
    program, labels = [], {}
    for line in expanded:
        if line.endswith(":"):
            labels.setdefault(line[:-1], []).append(len(program))
        elif line.startswith(".p2align "):
            # Only jumped-over padding is supported; it executes no work.
            if not program or program[-1][0] != "jmp":
                raise ValueError("C1 alignment padding must be jumped over")
        else:
            mnemonic, _, operands = line.partition(" ")
            args = re.split(r",\s*(?![^()]*\))", operands.strip()) if operands else []
            program.append((mnemonic, args))
    vectors = {name: tuple(float(v) for v in values.split(",")) for name, values in
               re.findall(r"^(\w+):\s*\.double ([^\n]+)$", source, re.M)}
    arrays = {name: expression(size, constants) for name, size in
              re.findall(r"^(\w+):\s*\.zero ([^\n]+)$", source, re.M)}
    return program, labels, constants, vectors, arrays


def execute(source, header, workload, n, max_steps=None):
    program, labels, constants, vectors, arrays = payload_program(source, header, workload, n)
    registers, xmm, memory = {}, {}, {}
    undefined = object()
    bases = {name: 0x1000 + i * 0x10000 for i, name in enumerate(arrays)}
    for name, size in arrays.items():
        memory.update({bases[name] + i: 0 for i in range(0, size, 8)})
    aliases = {"eax": ("rax", 32), "al": ("rax", 8), "ecx": ("rcx", 32),
               "edx": ("rdx", 32), "r8d": ("r8", 32)}
    mask64 = (1 << 64) - 1

    def register(name):
        if name in aliases:
            return aliases[name]
        if name in ("rax", "rcx", "rdx", "rdi", "r8"):
            return name, 64
        raise ValueError(f"unsupported C1 register: {name}")

    def address(operand):
        match = re.fullmatch(r"\(%(\w+),%(\w+),([1248])\)", operand)
        if not match:
            raise ValueError(f"unsupported C1 memory operand: {operand}")
        base, index, scale = match.groups()
        addr = read("%" + base) + read("%" + index) * int(scale)
        if addr not in memory:
            raise ValueError(f"C1 memory outside declared array: {operand}")
        return addr

    def read(operand):
        if operand.startswith("$"):
            return expression(operand[1:], constants)
        if operand.startswith("%"):
            name, bits = register(operand[1:])
            return registers.get(name, 0) & ((1 << bits) - 1)
        return memory[address(operand)]

    def write(operand, value):
        if operand.startswith("%"):
            name, bits = register(operand[1:])
            mask = (1 << bits) - 1
            # 32-bit writes zero-extend, while AL preserves the high bits.
            registers[name] = ((registers.get(name, 0) & ~mask) if bits == 8 else 0) | (value & mask)
        else:
            memory[address(operand)] = value & mask64

    def vector(operand):
        if re.fullmatch(r"%xmm[012]", operand):
            return xmm[operand]
        match = re.fullmatch(r"(\w+)\(%rip\)", operand)
        if match and match[1] in vectors:
            return vectors[match[1]]
        raise ValueError(f"unsupported C1 vector operand: {operand}")

    def jump(target, pc):
        if re.fullmatch(r"\d+[fb]", target):
            positions = labels[target[:-1]]
            if target[-1] == "f":
                return next(i for i in positions if i > pc)
            return max(i for i in positions if i <= pc)
        positions = labels[target]
        if len(positions) != 1:
            raise ValueError(f"ambiguous C1 label: {target}")
        return positions[0]

    # Compile operands once, so the million-iteration regression stays light.
    # Each operation still executes in order; no reference formula shortcuts.
    operations = []
    for pc, (op, args) in enumerate(program):
        def scalar(arg):
            if arg.startswith("$"):
                value = read(arg)
                return lambda: value
            return lambda: read(arg)

        if op in ("mov", "xor", "add", "and", "test") and len(args) == 2:
            src, dst = scalar(args[0]), args[1]
            if op == "mov":
                action = lambda src=src, dst=dst: (write(dst, src()), None)[1]
            else:
                fn = {"xor": operator.xor, "add": operator.add,
                      "and": operator.and_, "test": operator.and_}[op]
                def action(src=src, dst=dst, fn=fn, op=op):
                    value = fn(read(dst), src())
                    if op != "test":
                        write(dst, value)
                        value = read(dst)
                    return value == 0
        elif op in ("inc", "dec") and len(args) == 1:
            def action(dst=args[0], delta=1 if op == "inc" else -1):
                write(dst, read(dst) + delta)
                return read(dst) == 0
        elif op == "imul" and len(args) == 3:
            def action(a=scalar(args[0]), b=scalar(args[1]), dst=args[2]):
                write(dst, a() * b())
                return undefined  # IMUL leaves ZF undefined.
        elif op == "lea" and len(args) == 2:
            match = re.fullmatch(r"(\w+)\(%rip\)", args[0])
            if not match or match[1] not in bases:
                raise ValueError(f"unsupported C1 LEA: {args}")
            action = lambda dst=args[1], base=bases[match[1]]: (write(dst, base), None)[1]
        elif op in ("movapd", "addpd", "unpckhpd") and len(args) == 2:
            def action(src=args[0], dst=args[1], op=op):
                a = vector(src)
                if op == "movapd":
                    value = a
                else:
                    b = vector(dst)
                    value = (b[0] + a[0], b[1] + a[1]) if op == "addpd" else (b[1], a[1])
                xmm[dst] = value
                return None
        elif op == "shufpd" and len(args) == 3:
            def action(imm=read(args[0]), src=args[1], dst=args[2]):
                a, b = vector(src), vector(dst)
                xmm[dst] = b[imm & 1], a[(imm >> 1) & 1]
                return None
        elif op == "cvttsd2si" and len(args) == 2:
            action = lambda src=args[0], dst=args[1]: (write(dst, int(vector(src)[0])), None)[1]
        elif op in ("jmp", "jz", "jnz") and len(args) == 1:
            operations.append((op, jump(args[0], pc)))
            continue
        elif op == "ret" and not args:
            operations.append((op, None))
            continue
        else:
            raise ValueError(f"unsupported C1 instruction: {op} {args}")
        operations.append(("step", action))
    pc, steps, zero = 0, 0, undefined
    limit = max_steps if max_steps is not None else 10000 + len(program) * (n + 256)
    while steps < limit:
        op, arg = operations[pc]
        steps += 1
        if op == "ret":
            return read("%rax"), steps
        if op in ("jz", "jnz") and zero is undefined:
            raise ValueError("C1 branch uses undefined ZF")
        if op == "jmp" or op == "jz" and zero or op == "jnz" and not zero:
            pc = arg
            continue
        if op == "step":
            result = arg()
            if result is not None:
                zero = result
        pc += 1
    raise ValueError("C1 payload exceeded instruction limit")

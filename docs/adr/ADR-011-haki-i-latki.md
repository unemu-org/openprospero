# ADR-011 — Haki i łatki poza naszym kodem

Status: przyjęte

## Decyzja

Zmiany w drzewie FreeBSD poza `sys/compat` są dozwolone tylko jako nazwane haki z tego rejestru.
Każdy hak ma uzasadnienie, łatkę w `tools/build/patches/`, test i nie zawiera nazw OpenProspero,
żeby dało się go zaproponować upstreamowi.

## Rejestr

| Hak | Plik | Powód | Stan |
|---|---|---|---|
| `SYSTRACE_ABI_HEADER` | `sys/cddl/dev/systrace/systrace.c` (+20 linii) | Provider DTrace dla ABI spoza drzewa; zależność od natywnego `systrace` (S17) | przyjęty; do zgłoszenia upstream |
| Łatka hosta `mktables` | `lib/libsysdecode/mktables` | Build z macOS (S08); nie zmienia wyniku | przyjęta; do zgłoszenia upstream |
| Łatka QEMU kick | `tools/qemu/patches/vhost-user-kick-pipe.patch` (QEMU hw/virtio/vhost-user.c, 3 linie) | vhost-user na macOS: notifier kick to pipe, zapis do końca odczytu daje EBADF (S09); tylko build na Macu | przyjęta; poprawka gotowa do zgłoszenia upstream |
| Slot kqueue −12 (zależność bez łatki) | sys/compat/sce/sce_event.c (kqueue_add_filteropts) | Filtry Sony −13/−14/−15/−20/−23 w wolnym slocie EVFILT_SENDFILE ze złożeniem filtra w górny bajt identu, różnowartościowym dzięki walidacji (S03, op-5xv.6); działa, dopóki stable/15 nie używa slotu | przyjęty 2026-10-18; hak w kern_event.c tylko gdy Prospero potrzebuje więcej filtrów |

## Konsekwencje

Strona 16 KiB nie potrzebuje haka (S07). Kandydatka: typy pamięci w `vm` (S02).

## Ponowna ocena

Przy każdym nowym haku i przy każdym rebase na kolejne wydanie 15.x.

## Poprawki

- 2026-10-18: łatki FreeBSD są w `tools/build/patches/`, łatki QEMU w `tools/qemu/patches/` (wersje do zgłoszenia w `upstream/`). Łatka `vhost-user-base-reconnect.patch` jest opcjonalna (`QEMU_EXTRA`, op-5ry.34), nie wchodzi do domyślnego buildu i nie jest hakiem tego rejestru.

- 2026-10-20 (decyzja właściciela): obok rejestru haków prowadzimy listę kontrolną wewnętrznych
  interfejsów FreeBSD, z których korzysta moduł `orbis.ko` (`sys/compat/orbis`, `sys/compat/sce`).
  To nie są łatki, ale FreeBSD nie gwarantuje ich stabilności między wydaniami, więc przy każdym
  rebase sprawdzamy je razem z hakami. Nowe użycie wewnętrznego interfejsu dopisuje się tutaj w tym
  samym commicie. Stan na `270fbb4`:

  | Obszar | Interfejsy | Gdzie |
  |---|---|---|
  | Personality i exec | `struct sysentvec` (pola `sv_table`, `sv_fetch_syscall_args`, `sv_copyout_auxargs`, `sv_fixlimit`, `sv_onexec_old`, `sv_onexit`, `sv_psstrings`, `sv_shared_page_base`, `sv_usrstack`, `sv_stackprot`, `sv_flags`, `sv_syscallnames`), `exec_register`/`exec_unregister`, `exec_new_vmspace`, `exec_map_stack`, `exec_onexec_old`, `exec_check_permissions`, `elf64_coredump`, `DECLARE_MODULE` | `orbis_sysvec.c`, `imgact_sce.c`, `sce_image.c`, `sce_dynlib_sys.c` |
  | Mapa pamięci | `kern_mmap`, `kern_munmap`, `kern_mprotect`, `kern_mmap_racct_check`, `vm_mmap_object`, `vm_mmap_to_errno`, `vm_map_find`, `vm_map_fixed`, `vm_map_insert`, `vm_map_delete`, `vm_map_remove`, `vm_map_protect`, `vm_map_lookup_entry`, `vm_map_entry_succ`, `vm_map_check_protection`, `vm_map_range_valid`, `vm_map_lock*` | `sce_vm.c`, `sce_dynlib.c`, `imgact_sce.c`, `orbis_sysvec.c` |
  | Limity i rozliczanie | `kern_proc_setrlimit`, `racct_set`, `racct_set_force` | `orbis_sysvec.c`, `imgact_sce.c` |
  | Pliki | `namei`, `vn_open_vnode`, `vn_close`, `vn_lock`, `vn_rdwr` | `sce_dynlib_sys.c`, `imgact_sce.c`, `sce_image.c` |
  | Sysctl | `sys___sysctl`, `kernel_sysctl`, `sysctl_handle_int`, `sysctl_wire_old_buffer`; numery `{0,1..6}` (name, next, name2oid, oidfmt, opis) | `sce_sysctl.c`, `sce_dbg.c` |
  | Procesy i wątki | `pfind`, `p_cansee`, `sys_thr_kill`, `sys_thr_set_name`, `kern_clock_gettime` | `sce_sysctl.c`, `orbis_misc.c`, `sce_clock.c` |
  | Zdarzenia | `kern_kevent`, `kqueue_add_filteropts`, `kqueue_del_filteropts`; wolny slot −12 (`EVFILT_SENDFILE`) z rejestru wyżej | `sce_event.c` |
  | Tracing | `SDT_PROVIDER_*`, `SDT_PROBE*`; hak `SYSTRACE_ABI_HEADER` z rejestru | `orbis_sysvec.c`, adaptery |
  | Konfiguracja | opcje `COMPAT_FREEBSD10/11/12`, `KDTRACE_HOOKS`, `KDB`, `DDB` | `kernel/conf/OPENPROSPERO` |

  | Tożsamość procesu (op-gf6.5) | `vn_vptocnp`, `rootvnode`, `VV_ROOT`, `mnt_vnodecovered`/`v_mountedhere`, `VN_IS_DOOMED`, `cr_prison->pr_root`, `tdsignal`, `pfind`, `p_cansee` | `sce_authinfo.c`, `sce_sysctl.c` |
  | Direct memory (op-gf6.7) | `vm_pager_allocate(OBJT_PHYS)`, `vm_object_*` (referencje, `vm_object_page_remove`), `make_dev`/`destroy_dev` z `d_mmap_single`, `kern_ioctl` | `sce_dmem.c`, `sce_vm.c` |
  | Sony IPMI (op-gf6.16, krok 1; zależność bez łatek) | `osd_jail_register`/`osd_jail_deregister`, `osd_jail_get`, `osd_jail_set_reserved`, `osd_reserve`/`osd_free_reserved`, `PR_METHOD_ATTACH`, `prison0`, `pr_parent`/`pr_mtx`, `cv_wait_sig`, `cv_timedwait_sig_sbt` (`C_ABSOLUTE`), `sbinuptime`/`SBT_1US`, `refcount_*`; istniejące haki `sce_proc_hold`/detach | `sce_ipmi.c`, `sce_dynlib.c`; polityka i testy: `docs/research/m3-ipmi-step1.md` |
  | Sony processes only in a jail (op-gf6.24; no patch) | `jailed()`, `td_ucred->cr_prison`, `imgp->execpath`, `ppsratecheck`; sysctl flag `CTLFLAG_PRISON` (its write rule in `sysctl_root`) | `imgact_sce.c`, `sce_event.c`; reasons: `docs/research/m3-sony-jail.md` |

## Źródła

- [OpenProspero — plan techniczny v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), sekcja „Decyzje architektoniczne”.
- Łatki FreeBSD: [`tools/build/patches/`](../../tools/build/patches/); łatki QEMU: [`tools/qemu/patches/`](../../tools/qemu/patches/).
- Rozdziały, które powołują się na ten ADR: [02 Kernel bazowy](../architecture/02-kernel.md),
  [06 Procesy, wątki, sygnały, zdarzenia](../architecture/06-procesy-watki.md),
  [09 Grafika](../architecture/09-grafika.md), [10 Diagnostyka i tracing](../architecture/10-diagnostyka.md),
  [13 Środowiska, build i repozytorium](../architecture/13-srodowiska-build.md),
  [15 Ryzyka i spiki](../architecture/15-ryzyka.md).
- Spike S02 (`op-5ry.6`): [s02-direct-memory.md](../research/s02-direct-memory.md).
- Spike S03 (`op-5ry.7`): [s03-equeue.md](../research/s03-equeue.md); utwardzenie `op-5xv.6`:
  [harden-personality.md](../research/harden-personality.md).
- Spike S07 (`op-5ry.11`): [s07-pages16k.md](../research/s07-pages16k.md).
- Spike S08 (`op-5ry.12`): [s08-build-boot-tcg.md](../research/s08-build-boot-tcg.md).
- Spike S09 (`op-5ry.13`): [s09-vhost-user-macos.md](../research/s09-vhost-user-macos.md).
- Spike S17 (`op-5ry.21`): [s17-systrace-orbis.md](../research/s17-systrace-orbis.md).

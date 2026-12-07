"""Per-launch clock policy for the shared amd64 image; no CPUID overrides."""
import os
import sys


def qemu_args(env=None, arch='amd64'):
    env = os.environ if env is None else env
    accel = env.get('ACCEL')
    if not accel:
        accel = 'kvm' if sys.platform.startswith('linux') and os.access('/dev/kvm', os.W_OK) else 'tcg'
    if arch == 'amd64' and accel == 'kvm':
        # FreeBSD loader's product_vars reads this before kernel tunables.
        return ['-smbios', 'type=1,product=OpenProspero-KVM-TSC']
    return []

"""Run the real module event handler with registration side effects observed."""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import unittest

SCE = Path(__file__).resolve().parents[2] / "kernel/sys/compat/sce"


class Preload(unittest.TestCase):
    def test_late_load_fails_before_any_registration(self):
        # A GEOM module in the same KLD would bypass this handler's refusal.
        self.assertNotIn('DECLARE_GEOM_CLASS(', (SCE / 'sce_lvd.c').read_text())
        # Policy module declarations would likewise bypass personality admission.
        policy = (SCE / 'sce_mount.c').read_text()
        self.assertNotRegex(policy, r'\b(?:MAC_POLICY_SET|DECLARE_MODULE)\s*\(')
        source = (SCE / "imgact_sce.c").read_text()
        handler = source[source.index("static int\nsce_modevent("):
                         source.index("static moduledata_t sce_mod")]
        harness = r'''
#include <stdbool.h>
#include <stdio.h>
#include <errno.h>
#include <assert.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define MOD_LOAD 1
#define MOD_QUIESCE 2
#define MOD_UNLOAD 3
typedef void *module_t;
static int events, fail_av, fail_scanin, fail_npdrm, fail_icc, fail_devact, fail_hid, fail_mbus, fail_graphics, fail_codec, fail_sshot, fail_hmd, fail_rng, fail_sbl_srv, fail_lvd, fail_pfsctl, fail_pfs_create, fail_audio;
static bool sbl_live, rng_live, lvd_live, pfsctl_live, pfs_create_live, audio_live;
/* Track the substitution cache separately from device-registration counts. */
static bool substitute_live, fail_substitute;
#define sce_dynlib_substitute_load() (fail_substitute ? ENOMEM : (substitute_live = true, 0))
#define sce_dynlib_substitute_unload() (substitute_live = false)
#define LINKER_FILE_MODULES 2
static struct { int flags; } file;
#define module_file(mod) ((void)(mod), &file)
static bool sce_inuse(void) { return false; }
static bool net_busy;
static bool sce_netif_busy(void) { return net_busy; }
#define sce_fork_load() (++events, 0)
#define sce_fork_unload() (++events)
#define exec_register(p) (++events, 0)
#define exec_unregister(p) (++events, 0)
#define sce_dmem_load() (++events, 0)
#define sce_dmem_unload() (++events)
#define sce_dipsw_load() (++events, 0)
#define sce_dipsw_unload() (++events)
#define sce_metadbg_load() (++events, 0)
#define sce_metadbg_unload() (++events)
#define sce_av_load() (++events, fail_av ? EEXIST : 0)
#define sce_av_unload() (++events)
#define sce_scanin_load() (++events, fail_scanin ? EEXIST : 0)
#define sce_scanin_unload() (++events)
#define sce_npdrm_load() (++events, fail_npdrm ? EEXIST : 0)
#define sce_npdrm_unload() (++events)
#define sce_icc_load() (++events, fail_icc ? EEXIST : 0)
#define sce_icc_unload() (++events)
#define sce_devact_load() (++events, fail_devact ? EEXIST : 0)
#define sce_devact_unload() (++events)
#define sce_hid_load() (++events, fail_hid ? EEXIST : 0)
#define sce_hid_unload() (++events)
#define sce_mbus_load() (++events, fail_mbus ? EEXIST : 0)
#define sce_mbus_unload() (++events)
#define orbis_graphics_load() (++events, fail_graphics ? EEXIST : 0)
#define orbis_graphics_unload() (++events)
#define orbis_codec_load() (++events, fail_codec ? EEXIST : 0)
#define orbis_codec_unload() (++events)
#define sce_sshot_load() (++events, fail_sshot ? EEXIST : 0)
#define sce_sshot_unload() (++events)
#define sce_hmd_load() (++events, fail_hmd ? EEXIST : 0)
#define sce_hmd_unload() (++events)
#define sce_rng_load() (++events, fail_rng ? EEXIST : (rng_live = true, 0))
#define sce_rng_unload() (++events, rng_live = false)
#define sce_sbl_srv_load() (++events, fail_sbl_srv ? EEXIST : (sbl_live = true, 0))
#define sce_sbl_srv_unload() (++events, sbl_live = false)
#define sce_lvd_load() (++events, fail_lvd ? EEXIST : (lvd_live = true, 0))
#define sce_lvd_unload() (++events, lvd_live = false)
#define sce_pfsctl_load() (++events, fail_pfsctl ? EEXIST : (pfsctl_live = true, 0))
#define sce_pfsctl_unload() (assert(!pfs_create_live), ++events, pfsctl_live = false)
#define sce_pfs_create_load() (assert(pfsctl_live), ++events, fail_pfs_create ? EEXIST : (pfs_create_live = true, 0))
#define sce_pfs_create_unload() (assert(pfsctl_live && pfs_create_live), ++events, pfs_create_live = false)
#define sce_audio_load() (++events, fail_audio ? EEXIST : (audio_live = true, 0))
#define sce_audio_unload() (++events, audio_live = false)
#define sce_event_unload() (++events, 0)
@HANDLER@
int main(void) {
 /* Not enrolled for preload, including loads before cold is cleared. */
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EOPNOTSUPP || events != 0) return 1;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 0) return 2;
 file.flags = LINKER_FILE_MODULES;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != 0 || events != 22 || !substitute_live || !audio_live || !sbl_live || !rng_live || !lvd_live || !pfsctl_live || !pfs_create_live) return 3;
 events = 0;
 /* Both event paths preserve registrations while native completion still
  * holds a callback socket, including forced unload without QUIESCE. */
 net_busy = true;
 if (sce_modevent(NULL, MOD_QUIESCE, NULL) != EBUSY || events != 0) return 29;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != EBUSY || events != 0) return 30;
 net_busy = false;
 if (sce_modevent(NULL, MOD_QUIESCE, NULL) != 0 || events != 0) return 31;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 23 || substitute_live || audio_live || sbl_live || rng_live || lvd_live || pfsctl_live || pfs_create_live) return 4;
 /* A failed AV load unwinds metadbg, dipsw, dmem, exec and fork hooks. */
 events = 0; fail_av = 1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 11) return 7;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 11) return 8;
 events=0; fail_av=0; fail_scanin=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 13) return 9;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 13) return 10;
 /* NPDRM failure must also destroy the successfully loaded scanin node. */
 events=0; fail_scanin=0; fail_npdrm=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 15) return 11;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 15) return 12;
 /* ICC failure must unwind NPDRM and every earlier device. */
 events=0; fail_npdrm=0; fail_icc=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 17) return 13;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 17) return 14;
 /* DevAct failure must unwind ICC and every earlier device. */
 events=0; fail_icc=0; fail_devact=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 19) return 15;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 19) return 16;
 events=0; fail_devact=0; fail_hid=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 21) return 17;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 21) return 18;
 /* Mbus failure must release HID before earlier devices; unload is inert. */
 events=0; fail_hid=0; fail_mbus=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 23) return 27;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 23) return 28;
 events=0; fail_mbus=0; fail_graphics=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 25) return 19;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 25) return 20;
 events=0; fail_graphics=0; fail_codec=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 27) return 21;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 27) return 22;
 /* Screenshot-node failure must unwind codecs and every earlier device. */
 events=0; fail_codec=0; fail_sshot=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 29) return 23;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 29) return 24;
 events=0; fail_sshot=0; fail_hmd=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 31) return 25;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 31) return 26;
 /* RNG failure unwinds HMD and every prior registration. */
 events=0; fail_hmd=0; fail_rng=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 33) return 32;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 33) return 33;
 /* SBL failure must unwind RNG as well; failed LOAD has inert UNLOAD. */
 events=0; fail_rng=0; fail_sbl_srv=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 35 ||
     sbl_live || rng_live) return 34;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 35) return 35;
 /* LVD registration failure unwinds SBL and every preceding device. */
 events=0; fail_sbl_srv=0; fail_lvd=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 37 ||
     sbl_live || rng_live || lvd_live) return 36;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 37) return 37;
 /* PFS registration failure unwinds LVD and every preceding device. */
 events=0; fail_lvd=0; fail_pfsctl=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 39 ||
     sbl_live || rng_live || lvd_live || pfsctl_live) return 38;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 39) return 39;
 /* MAC registration failure must unwind PFS and all earlier registrations. */
 events=0; fail_pfsctl=0; fail_pfs_create=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 41 ||
     sbl_live || rng_live || lvd_live || pfsctl_live || pfs_create_live) return 40;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 41) return 41;
 /* Audio cloner failure unwinds the already active PFS create policy. */
 events=0; fail_pfs_create=0; fail_audio=1;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EEXIST || events != 43 ||
     audio_live || sbl_live || rng_live || lvd_live || pfsctl_live || pfs_create_live) return 42;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 43) return 43;
 if (substitute_live) return 44;
 /* Cache callback registration failure unwinds exec/fork before devices. */
 events=0; fail_audio=0; fail_substitute=true;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != ENOMEM || events != 4 || substitute_live) return 45;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 4) return 46;
 /* preload_finish clears this flag before userspace can kldload/reload. */
 file.flags = 0; events = 0;
 if (sce_modevent(NULL, MOD_LOAD, NULL) != EOPNOTSUPP || events != 0) return 5;
 if (sce_modevent(NULL, MOD_UNLOAD, NULL) != 0 || events != 0) return 6;
 return 0;
}
'''.replace("@HANDLER@", handler)
        with tempfile.TemporaryDirectory(prefix="sce-preload-") as temp:
            c = Path(temp, "preload.c")
            c.write_text(harness)
            exe = Path(temp, "preload")
            subprocess.run([os.environ.get("CC") or shutil.which("clang"),
                            "-Wall", "-Wextra", "-Werror", str(c), "-o", str(exe)], check=True)
            result = subprocess.run([str(exe)], text=True, capture_output=True, check=True)
            self.assertEqual(result.stdout.count("late loading refused"), 2)

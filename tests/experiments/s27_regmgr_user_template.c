/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * op-hdt.10 step 2: USER template InitVals only; never current user records.
 * No RegMgr setter/reset/init, UserService call, credentials or identity reads.
 * String/binary contents and hashes are never printed, including name,
 * passcode, account and token templates. Only shapes/equality are reported.
 *
 * READ: SceShellCore.elf@11.00+0x5ef280: 215 main-body InitVal call sites
 * +0x5ef2ca..+0x5f1d7c, plus parental tail +0x5f1fc6 (216th field).
 * ID/type/size triples cross-checked against Sce.Vsh.Registry.dll.sprx,
 * sha256 36a4528fdec0649a7be20d6c96187fc31296b716e58f52b75c1e29bb49654e0e,
 * using host/regmgr_keys.py's indexed accessor/metadata join.
 * These are semantic probe inputs, not firmware bytes or disassembly.
 * READ wrappers/raw five-argument forms: docs/research/t2-regmgr.md,
 * libSceRegMgr+0x470/+0x4e0/+0x540; t2_regmgr_initval.c.
 * Control/spot integers: s27_regmgr_user_initval.expected (a15b3f6).
 * All calls are original InitVal exports resolved with ps4abi_resolve or
 * raw syscall 532 ops 7/8/9. No writable static data or pointer tables.
 * Runbook/record contract: s27_regmgr_user_template.md.
 *
 * ps4-abi table
 */
#include "ps4abi.h"

#define MAX_VALUE 841u
#define BUFFER_SIZE (16u + MAX_VALUE + 16u)
#define MAIN_FIELDS 215u

struct key { unsigned id, type, size; };
static const struct key template_keys[] = {
    { 0x07800100u, 0, 4 }, /* 1: user_id */
    { 0x07800200u, 1, 17 }, /* 2: user_name */
    { 0x07800300u, 1, 16 }, /* 3: passcode */
    { 0x07800400u, 0, 4 }, /* 4: auto_login */
    { 0x07800700u, 0, 4 }, /* 5: notification */
    { 0x07801000u, 0, 4 }, /* 6: notifi_behavior */
    { 0x07801a00u, 0, 4 }, /* 7: feature_flag */
    { 0x07800900u, 0, 4 }, /* 8: last_login_orde */
    { 0x07800800u, 0, 4 }, /* 9: login_flag */
    { 0x07800f00u, 0, 4 }, /* 10: user_status */
    { 0x07807801u, 0, 4 }, /* 11: REMOTEPLAY_rp_enable */
    { 0x07804000u, 1, 32 }, /* 12: account_remarks */
    { 0x07800a00u, 0, 4 }, /* 13: discplayer_flag */
    { 0x07800b00u, 0, 4 }, /* 14: friend_flag */
    { 0x07801100u, 2, 8 }, /* 15: friend_cllf */
    { 0x0780e401u, 0, 4 }, /* 16: SAVEDATA_sort */
    { 0x0780e402u, 0, 4 }, /* 17: SAVEDATA_auto_upload */
    { 0x0780e403u, 0, 4 }, /* 18: SAVEDATA_tutorial_flag */
    { 0x0780d001u, 0, 4 }, /* 19: FACE_RECOG_register_count */
    { 0x0780d002u, 0, 4 }, /* 20: FACE_RECOG_delete_count */
    { 0x0780d101u, 0, 4 }, /* 21: VOICE_RECOG_tutorial_state */
    { 0x0780d102u, 0, 4 }, /* 22: VOICE_RECOG_last_used_osk */
    { 0x07800d00u, 0, 4 }, /* 23: app_sort_order */
    { 0x07806401u, 0, 4 }, /* 24: TOPMENU_limit_item */
    { 0x07806402u, 0, 4 }, /* 25: TOPMENU_tutorial_flag */
    { 0x07806403u, 0, 4 }, /* 26: TOPMENU_notificatn_flag */
    { 0x07800e00u, 0, 4 }, /* 27: created_version */
    { 0x0780b003u, 0, 4 }, /* 28: NP_age_verified */
    { 0x0780b004u, 0, 4 }, /* 29: NP_auth_error_flag */
    { 0x0780b00bu, 0, 4 }, /* 30: NP_acct_upg_flag */
    { 0x07800500u, 2, 8 }, /* 31: account_id */
    { 0x0780b00cu, 1, 17 }, /* 32: NP_online_id */
    { 0x0780b008u, 1, 37 }, /* 33: NP_offl_account_id */
    { 0x0780b001u, 0, 4 }, /* 34: NP_fake_plus */
    { 0x0780b007u, 1, 17 }, /* 35: NP_env */
    { 0x0780b009u, 0, 4 }, /* 36: NP_sub_account */
    { 0x0780b00au, 0, 4 }, /* 37: NP_offl_acct_adult */
    { 0x07800600u, 1, 65 }, /* 38: signin_id */
    { 0x0780b002u, 0, 4 }, /* 39: NP_is_quick_signup */
    { 0x0780b005u, 1, 31 }, /* 40: NP_psnpw_for_debug */
    { 0x0780b00du, 1, 65 }, /* 41: NP_np_id */
    { 0x0780b00eu, 1, 3 }, /* 42: NP_country_code */
    { 0x0780b00fu, 1, 6 }, /* 43: NP_language_code */
    { 0x0780b010u, 1, 36 }, /* 44: NP_language_code_2 */
    { 0x0780b011u, 1, 11 }, /* 45: NP_date_of_birth */
    { 0x0780b012u, 0, 4 }, /* 46: NP_age */
    { 0x0780b013u, 1, 65 }, /* 47: NP_m_account_id */
    { 0x0780a001u, 0, 4 }, /* 48: DEVICE_vol_geusb */
    { 0x0780a002u, 0, 4 }, /* 49: DEVICE_vol_genusb_id */
    { 0x0780a003u, 0, 4 }, /* 50: DEVICE_vol_ds4_speaker */
    { 0x0780a004u, 0, 4 }, /* 51: DEVICE_vol_other */
    { 0x0780a006u, 0, 4 }, /* 52: DEVICE_vol_sidetone */
    { 0x0780a00cu, 0, 4 }, /* 53: DEVICE_vol_sidetone_mp */
    { 0x0780a005u, 0, 4 }, /* 54: DEVICE_vibration */
    { 0x0780a007u, 0, 4 }, /* 55: DEVICE_lightbar_bright */
    { 0x0780a008u, 0, 4 }, /* 56: DEVICE_mouse_type */
    { 0x0780a009u, 0, 4 }, /* 57: DEVICE_pointer_speed */
    { 0x0780a00au, 0, 4 }, /* 58: DEVICE_hmu_brightness */
    { 0x0780a00bu, 0, 4 }, /* 59: DEVICE_hmu_zoom */
    { 0x0780a00du, 0, 4 }, /* 60: DEVICE_ipd_left */
    { 0x0780a00eu, 0, 4 }, /* 61: DEVICE_ipd_right */
    { 0x0780a00fu, 0, 4 }, /* 62: DEVICE_hold_aout_dev */
    { 0x07808017u, 0, 4 }, /* 63: IME_arabic */
    { 0x07808001u, 0, 4 }, /* 64: IME_danish */
    { 0x07808002u, 0, 4 }, /* 65: IME_dutch */
    { 0x07808003u, 0, 4 }, /* 66: IME_english_uk */
    { 0x07808004u, 0, 4 }, /* 67: IME_english_us */
    { 0x07808005u, 0, 4 }, /* 68: IME_finnish */
    { 0x07808006u, 0, 4 }, /* 69: IME_french */
    { 0x07808018u, 0, 4 }, /* 70: IME_french_ca */
    { 0x07808007u, 0, 4 }, /* 71: IME_german */
    { 0x07808008u, 0, 4 }, /* 72: IME_italian */
    { 0x07808009u, 0, 4 }, /* 73: IME_japanese */
    { 0x0780800au, 0, 4 }, /* 74: IME_korean */
    { 0x0780800bu, 0, 4 }, /* 75: IME_norwegian */
    { 0x0780800cu, 0, 4 }, /* 76: IME_polish */
    { 0x0780800du, 0, 4 }, /* 77: IME_portuguese */
    { 0x0780800eu, 0, 4 }, /* 78: IME_portuguese_br */
    { 0x0780800fu, 0, 4 }, /* 79: IME_russian */
    { 0x07808010u, 0, 4 }, /* 80: IME_spanish */
    { 0x07808011u, 0, 4 }, /* 81: IME_spanish_la */
    { 0x07808012u, 0, 4 }, /* 82: IME_swedish */
    { 0x07808013u, 0, 4 }, /* 83: IME_sm_chinese */
    { 0x07808014u, 0, 4 }, /* 84: IME_tr_chinese_hk */
    { 0x07808015u, 0, 4 }, /* 85: IME_tr_chinese_tw */
    { 0x07808016u, 0, 4 }, /* 86: IME_turkish */
    { 0x0780801au, 0, 4 }, /* 87: IME_czech */
    { 0x0780801fu, 0, 4 }, /* 88: IME_hungarian */
    { 0x0780801bu, 0, 4 }, /* 89: IME_greek */
    { 0x0780801eu, 0, 4 }, /* 90: IME_romanian */
    { 0x07808019u, 0, 4 }, /* 91: IME_thai */
    { 0x0780801du, 0, 4 }, /* 92: IME_vietnamese */
    { 0x0780801cu, 0, 4 }, /* 93: IME_indonesian */
    { 0x07808020u, 0, 4 }, /* 94: IME_ukrainian */
    { 0x07808080u, 0, 4 }, /* 95: IME_auto_capital */
    { 0x07808081u, 0, 4 }, /* 96: IME_last_unit */
    { 0x07808082u, 0, 4 }, /* 97: IME_predictive_text */
    { 0x07808083u, 0, 4 }, /* 98: IME_pointer_mode */
    { 0x07808084u, 0, 4 }, /* 99: IME_init_flag */
    { 0x07808085u, 0, 4 }, /* 100: IME_run_count */
    { 0x07809001u, 0, 4 }, /* 101: KEYBOARD_japanese_input */
    { 0x07809002u, 0, 4 }, /* 102: KEYBOARD_trchinese_input */
    { 0x07809004u, 0, 4 }, /* 103: KEYBOARD_type */
    { 0x07809005u, 0, 4 }, /* 104: KEYBOARD_starting_time */
    { 0x07809006u, 0, 4 }, /* 105: KEYBOARD_repeat_time */
    { 0x0780c001u, 0, 4 }, /* 106: GLS_facebook_enable */
    { 0x0780c002u, 0, 4 }, /* 107: GLS_twitter_enable */
    { 0x0780c003u, 0, 4 }, /* 108: GLS_live_quality */
    { 0x0780c012u, 0, 4 }, /* 109: GLS_live_quality2 */
    { 0x0780c013u, 0, 4 }, /* 110: GLS_live_quality3 */
    { 0x0780c023u, 0, 4 }, /* 111: GLS_live_quality4 */
    { 0x0780c02bu, 0, 4 }, /* 112: GLS_live_quality5 */
    { 0x0780c004u, 0, 4 }, /* 113: GLS_hide_camera */
    { 0x0780c005u, 0, 4 }, /* 114: GLS_mute_microphone */
    { 0x0780c006u, 0, 4 }, /* 115: GLS_bc_ui_layout */
    { 0x0780c007u, 1, 32 }, /* 116: GLS_bc_channel */
    { 0x0780c008u, 0, 4 }, /* 117: GLS_bc_service */
    { 0x0780c009u, 0, 4 }, /* 118: GLS_disable_rec */
    { 0x0780c00au, 0, 4 }, /* 119: GLS_hide_rcv_msg */
    { 0x0780c00bu, 1, 41 }, /* 120: GLS_access_token */
    { 0x0780c00cu, 1, 41 }, /* 121: GLS_access_token2 */
    { 0x0780c00eu, 1, 128 }, /* 122: GLS_access_token3 */
    { 0x0780c00du, 0, 4 }, /* 123: GLS_init_spectating */
    { 0x0780c010u, 0, 4 }, /* 124: GLS_msg_filter_lvl */
    { 0x0780c011u, 0, 4 }, /* 125: GLS_floating_msg */
    { 0x0780c014u, 1, 32 }, /* 126: GLS_anon_user_id */
    { 0x0780c015u, 0, 4 }, /* 127: GLS_lang_filter */
    { 0x0780c016u, 0, 4 }, /* 128: GLS_cam_position */
    { 0x0780c017u, 0, 4 }, /* 129: GLS_cam_size */
    { 0x0780c018u, 0, 4 }, /* 130: GLS_cam_bg_filter */
    { 0x0780c019u, 0, 4 }, /* 131: GLS_cam_effect */
    { 0x0780c01au, 0, 4 }, /* 132: GLS_cam_chroma_lvl */
    { 0x0780c01bu, 0, 4 }, /* 133: GLS_cam_transparent */
    { 0x0780c01cu, 0, 4 }, /* 134: GLS_cam_elim_lvl */
    { 0x0780c01du, 0, 4 }, /* 135: GLS_cam_reflect */
    { 0x0780c01eu, 0, 4 }, /* 136: GLS_cam_depth_lvl */
    { 0x0780c01fu, 0, 4 }, /* 137: GLS_cam_edge_lvl */
    { 0x0780c041u, 1, 841 }, /* 138: GLS_bc_cmt */
    { 0x0780c042u, 0, 4 }, /* 139: GLS_bc_cmt_color */
    { 0x0780c020u, 0, 4 }, /* 140: GLS_cam_brightness */
    { 0x0780c021u, 0, 4 }, /* 141: GLS_cam_contrast */
    { 0x0780c022u, 0, 4 }, /* 142: GLS_hint_flag */
    { 0x0780c043u, 1, 601 }, /* 143: GLS_bc_title */
    { 0x0780c026u, 0, 4 }, /* 144: GLS_bc_tags */
    { 0x0780c027u, 0, 4 }, /* 145: GLS_tts_flags */
    { 0x0780c028u, 0, 4 }, /* 146: GLS_tts_speed */
    { 0x0780c029u, 0, 4 }, /* 147: GLS_tts_pitch */
    { 0x0780c02au, 0, 4 }, /* 148: GLS_tts_volume */
    { 0x0780c025u, 0, 4 }, /* 149: GLS_lfps_sort_order */
    { 0x0780c024u, 2, 8 }, /* 150: GLS_cam_crop */
    { 0x0780c02cu, 1, 37 }, /* 151: GLS_community_id */
    { 0x0780c501u, 0, 4 }, /* 152: SHARE_status */
    { 0x0780c506u, 0, 4 }, /* 153: SHARE_status2 */
    { 0x0780c502u, 0, 4 }, /* 154: SHARE_button_assign */
    { 0x0780bc01u, 0, 4 }, /* 155: FILEBROWSER_sort_title */
    { 0x0780bc02u, 0, 4 }, /* 156: FILEBROWSER_sort_content */
    { 0x0780bc03u, 0, 4 }, /* 157: FILEBROWSER_filter */
    { 0x0780bd01u, 0, 4 }, /* 158: FILESELECTOR_sort_title */
    { 0x0780bd02u, 0, 4 }, /* 159: FILESELECTOR_sort_content */
    { 0x0780bd03u, 0, 4 }, /* 160: FILESELECTOR_filter */
    { 0x0780c504u, 1, 81 }, /* 161: SHARE_dm_ac_token */
    { 0x0780c505u, 1, 81 }, /* 162: SHARE_dm_rf_token */
    { 0x0780dc01u, 1, 37 }, /* 163: THEME_entitlement_id */
    { 0x0780dc02u, 0, 4 }, /* 164: THEME_wave_color */
    { 0x0780dc03u, 0, 4 }, /* 165: THEME_is_home_shared */
    { 0x0780dc04u, 0, 4 }, /* 166: THEME_text_shadow */
    { 0x0780dc05u, 0, 4 }, /* 167: THEME_bgimg_wavecolor */
    { 0x0780dc06u, 0, 4 }, /* 168: THEME_bgimg_dimmer */
    { 0x0780dc07u, 0, 4 }, /* 169: THEME_bgimg_zoom */
    { 0x07806c01u, 0, 4 }, /* 170: ACCESSIBILITY_zoom */
    { 0x07806c02u, 0, 4 }, /* 171: ACCESSIBILITY_keyremap_enable */
    { 0x07806c03u, 2, 16 }, /* 172: ACCESSIBILITY_keyremap_data */
    { 0x07807c01u, 0, 4 }, /* 173: SHAREPLAY_framerate_host */
    { 0x07807c02u, 0, 4 }, /* 174: SHAREPLAY_resolution_host */
    { 0x07807c03u, 0, 4 }, /* 175: SHAREPLAY_flags */
    { 0x0780c601u, 0, 4 }, /* 176: PARTY_setting_flags */
    { 0x0780c602u, 1, 512 }, /* 177: PARTY_mute_list */
    { 0x0780c603u, 2, 240 }, /* 178: PARTY_mute_list_a */
    { 0x0780e001u, 0, 4 }, /* 179: EVENT_sort_event */
    { 0x0780e002u, 0, 4 }, /* 180: EVENT_sort_title */
    { 0x0780e003u, 0, 4 }, /* 181: EVENT_ui_flag */
    { 0x0780e004u, 0, 4 }, /* 182: EVENT_calendar_type */
    { 0x0780e005u, 0, 4 }, /* 183: EVENT_filter_team_ev */
    { 0x0780c701u, 0, 4 }, /* 184: PLAYTOGETHER_flags */
    { 0x0780f801u, 2, 64 }, /* 185: SYSTEMLOGGER_haccid */
    { 0x0780f803u, 0, 4 }, /* 186: SYSTEMLOGGER_haccid_clk_type */
    { 0x0780f802u, 2, 8 }, /* 187: SYSTEMLOGGER_haccid_ttl */
    { 0x0780e101u, 0, 4 }, /* 188: TEAM_show_about_team */
    { 0x0780b801u, 0, 4 }, /* 189: PBTC_flag */
    { 0x0780b802u, 0, 4 }, /* 190: PBTC_mode */
    { 0x0780b803u, 0, 4 }, /* 191: PBTC_tz_offset */
    { 0x0780b804u, 0, 4 }, /* 192: PBTC_additional_time */
    { 0x0780b805u, 0, 4 }, /* 193: PBTC_play_time */
    { 0x0780b806u, 2, 8 }, /* 194: PBTC_play_time_lud */
    { 0x0780b807u, 0, 4 }, /* 195: PBTC_mon_duration */
    { 0x0780b808u, 0, 4 }, /* 196: PBTC_mon_hours_start */
    { 0x0780b809u, 0, 4 }, /* 197: PBTC_mon_hours_end */
    { 0x0780b80au, 0, 4 }, /* 198: PBTC_tue_duration */
    { 0x0780b80bu, 0, 4 }, /* 199: PBTC_tue_hours_start */
    { 0x0780b80cu, 0, 4 }, /* 200: PBTC_tue_hours_end */
    { 0x0780b80du, 0, 4 }, /* 201: PBTC_wed_duration */
    { 0x0780b80eu, 0, 4 }, /* 202: PBTC_wed_hours_start */
    { 0x0780b80fu, 0, 4 }, /* 203: PBTC_wed_hours_end */
    { 0x0780b810u, 0, 4 }, /* 204: PBTC_thu_duration */
    { 0x0780b811u, 0, 4 }, /* 205: PBTC_thu_hours_start */
    { 0x0780b812u, 0, 4 }, /* 206: PBTC_thu_hours_end */
    { 0x0780b813u, 0, 4 }, /* 207: PBTC_fri_duration */
    { 0x0780b814u, 0, 4 }, /* 208: PBTC_fri_hours_start */
    { 0x0780b815u, 0, 4 }, /* 209: PBTC_fri_hours_end */
    { 0x0780b816u, 0, 4 }, /* 210: PBTC_sat_duration */
    { 0x0780b817u, 0, 4 }, /* 211: PBTC_sat_hours_start */
    { 0x0780b818u, 0, 4 }, /* 212: PBTC_sat_hours_end */
    { 0x0780b819u, 0, 4 }, /* 213: PBTC_sun_duration */
    { 0x0780b81au, 0, 4 }, /* 214: PBTC_sun_hours_start */
    { 0x0780b81bu, 0, 4 }, /* 215: PBTC_sun_hours_end */
};
/* Explicit additions, not guessed members of the 215-call main body. */
static const struct key extra_keys[] = {
    { 0x07805c07u, 0, 4 }, /* Parental tail: game_age_limit, +0x5f1fc6. */
    { 0x078f0100u, 0, 4 }, /* Slot 16: user_id. */
    { 0x078f0800u, 0, 4 }, /* Slot 16: login_flag. */
    { 0x078f0f00u, 0, 4 }, /* Slot 16: user_status. */
    { 0x078f0200u, 1, 17 }, /* Slot 16: name template; no bytes logged. */
    { 0x078f6c03u, 2, 16 } /* Slot 16: keyremap_data template. */
};
_Static_assert(sizeof template_keys / sizeof template_keys[0] == MAIN_FIELDS,
               "complete ShellCore main template list");
_Static_assert(sizeof(int) == 4 && sizeof(unsigned) == 4, "RegMgr words");

typedef int *(*error_fn)(void);
typedef int (*load_fn)(const char *, ps4abi_size, const void *, unsigned,
                       const void *, int *);
struct guarded_result {
    unsigned char before[16];
    int value;
    unsigned char after[16];
};
_Static_assert(__builtin_offsetof(struct guarded_result, value) == 16 &&
               __builtin_offsetof(struct guarded_result, after) == 20 &&
               sizeof(struct guarded_result) == 36, "adjacent status guards");
struct observation {
    union {
        unsigned aligned[(BUFFER_SIZE + 3) / 4];
        unsigned char bytes[BUFFER_SIZE];
    } storage;
    long rax;
    unsigned rc, guards, changed, shape, word;
    int attempted, cf, error, length, valid;
};

static const char *getter_name(unsigned type)
{
    switch (type) {
    case 0: return "sceRegMgrGetIntInitVal";
    case 1: return "sceRegMgrGetStrInitVal";
    default: return "sceRegMgrGetBinInitVal";
    }
}

static void fill(unsigned char *p, unsigned size, unsigned char byte)
{
    while (size--)
        *p++ = byte;
}

static int all(const unsigned char *p, unsigned size, unsigned char byte)
{
    while (size--)
        if (*p++ != byte)
            return 0;
    return 1;
}

static unsigned word(const unsigned char *p)
{
    return (unsigned)p[0] | ((unsigned)p[1] << 8) |
        ((unsigned)p[2] << 16) | ((unsigned)p[3] << 24);
}

static void prepare(struct observation *o, unsigned size, unsigned char sentinel)
{
    fill(o->storage.bytes, BUFFER_SIZE, sentinel);
    fill(o->storage.bytes, 16, 0xc3);
    fill(o->storage.bytes + 16 + size, 16, 0x3c);
    o->rax = -1;
    o->rc = 0xffffffffu; /* Not a result when attempted=0. */
    o->attempted = 0;
    o->cf = -1;
    o->error = -1;
    o->valid = 0;
}

static void inspect(struct observation *o, const struct key *key,
                    unsigned char sentinel)
{
    const unsigned char *p = o->storage.bytes + 16;
    unsigned i, size = key->size;
    o->guards = (unsigned)all(o->storage.bytes, 16, 0xc3) |
        ((unsigned)all(p + size, 16, 0x3c) << 1) |
        ((unsigned)all(p + size + 16, MAX_VALUE - size, sentinel) << 2);
    o->changed = 0;
    for (i = 0; i < size; i++)
        o->changed += p[i] != sentinel;
    o->word = key->type == 0 ? word(p) : 0; /* Never expose byte buffers. */
    o->length = -1;
    o->shape = o->changed == 0 ? 16u : 0u;
    if (key->type != 0) {
        if (all(p, size, 0))
            o->shape |= 1;
        if (key->type == 1) {
            for (i = 0; i < size && p[i] != 0; i++)
                ;
            o->length = (int)i; /* size means no NUL within capacity. */
            if (i == 0)
                o->shape |= 4;
            if (i == 1 && p[0] == 1)
                o->shape |= 8;
            if (size >= 2 && p[0] == 1 && all(p + 1, size - 1, 0))
                o->shape |= 2;
        } else if (size >= 4 && word(p) == 0x01100001u &&
                   all(p + 4, size - 4, 0)) {
            o->shape |= 2;
        }
    }
}

/* READ five-argument InitVal form; admit only int/str/bin initial ops. */
static long raw_initial(unsigned type, unsigned id, int *result, void *value,
                        unsigned size, int *failed)
{
    register long nr __asm__("rax") = 532;
    register long fourth __asm__("r10") = (long)value;
    register long fifth __asm__("r8") = (long)size;
    unsigned char carry;
    if (type > 2) {
        *failed = 1;
        return -1;
    }
    __asm__ volatile("syscall\n\tsetc %1"
                     : "+a"(nr), "=qm"(carry), "+r"(fourth), "+r"(fifth)
                     : "D"((long)(7 + type)), "S"((long)id), "d"(result)
                     : "rcx", "r9", "r11", "memory", "cc");
    *failed = carry != 0;
    return nr;
}

static void library_read(const struct key *key, unsigned char sentinel,
                         ps4abi_fn getter, error_fn error, struct observation *o)
{
    unsigned char *p = o->storage.bytes + 16;
    int *errp = 0;
    prepare(o, key->size, sentinel);
    if (getter) {
        if (error)
            errp = error();
        if (errp)
            *errp = 0;
        o->attempted = 1;
        if (key->type == 0)
            o->rc = (unsigned)((int (*)(unsigned, int *))getter)(key->id, (int *)p);
        else
            o->rc = (unsigned)((int (*)(unsigned, void *, ps4abi_size))getter)(
                key->id, p, key->size);
        if (errp)
            o->error = *errp;
    }
    inspect(o, key, sentinel);
    o->valid = o->attempted && o->rc == 0 && o->guards == 7;
}

static void raw_read(const struct key *key, unsigned char sentinel,
                     unsigned pass, struct observation *o)
{
    struct guarded_result result;
    prepare(o, key->size, sentinel);
    fill(result.before, 16, 0xc3);
    fill(result.after, 16, 0x3c);
    result.value = pass == 1 ? (int)0x13579bdfu : (int)0x2468ace0u;
    o->attempted = 1;
    o->rax = raw_initial(key->type, key->id, &result.value,
                         o->storage.bytes + 16, key->size, &o->cf);
    o->error = o->cf ? (int)o->rax : 0;
    o->rc = (unsigned)result.value;
    inspect(o, key, sentinel);
    o->guards |= (unsigned)all(result.before, 16, 0xc3) << 3;
    o->guards |= (unsigned)all(result.after, 16, 0x3c) << 4;
    o->valid = !o->cf && o->rax == 0 && o->rc == 0 && o->guards == 31;
}

/* Logical strings include their NUL; full=1 also compares untouched padding.
 * Unusable strings or failed calls never claim equality. No hashes emitted. */
static int equal(const struct observation *a, const struct observation *b,
                 const struct key *key, int full)
{
    unsigned i, size = key->size;
    if (!a->valid || !b->valid)
        return -1;
    if (!full && key->type == 1) {
        if (a->length == (int)size || b->length == (int)size)
            return -1;
        if (a->length != b->length)
            return 0;
        size = (unsigned)a->length + 1;
    }
    for (i = 0; i < size; i++)
        if (a->storage.bytes[16 + i] != b->storage.bytes[16 + i])
            return 0;
    return 1;
}

static unsigned sample(unsigned seq, const struct key *key,
                       ps4abi_fn getter, error_fn error)
{
    struct observation l1, l2, r1, r2;
    library_read(key, 0xa5, getter, error, &l1);
    raw_read(key, 0xa5, 1, &r1);
    library_read(key, 0x5a, getter, error, &l2);
    raw_read(key, 0x5a, 2, &r2);
    ps4abi_record("ut", "seq %u id %08x t %u n %u "
        "l1 %d/%08x/%d/%x/%u/%x/%08x/%d "
        "r1 %ld/%d/%d/%08x/%x/%u/%x/%08x/%d "
        "l2 %d/%08x/%d/%x/%u/%x/%08x/%d "
        "r2 %ld/%d/%d/%08x/%x/%u/%x/%08x/%d "
        "eq %d/%d/%d/%d full %d/%d/%d/%d",
        seq, key->id, key->type, key->size,
        l1.attempted, l1.rc, l1.error, l1.guards, l1.changed, l1.shape, l1.word, l1.length,
        r1.rax, r1.cf, r1.error, r1.rc, r1.guards, r1.changed, r1.shape, r1.word, r1.length,
        l2.attempted, l2.rc, l2.error, l2.guards, l2.changed, l2.shape, l2.word, l2.length,
        r2.rax, r2.cf, r2.error, r2.rc, r2.guards, r2.changed, r2.shape, r2.word, r2.length,
        equal(&l1, &r1, key, 0), equal(&l2, &r2, key, 0),
        equal(&l1, &l2, key, 0), equal(&r1, &r2, key, 0),
        equal(&l1, &r1, key, 1), equal(&l2, &r2, key, 1),
        equal(&l1, &l2, key, 1), equal(&r1, &r2, key, 1));
    return (unsigned)(l1.attempted + l2.attempted + 2);
}

void ps4abi_main(void)
{
    const struct key control = { 0x02040000u, 0, 4 };
    ps4abi_fn getters[3];
    error_fn error;
    unsigned i, seq = 1, keys = 0, calls = 0;
    unsigned count = 1 + MAIN_FIELDS + sizeof extra_keys / sizeof extra_keys[0];

    ps4abi_record("ut", "seq %u begin main 215 tail 1 spots 5 control 1 keys %u calls %u",
                  seq++, count, count * 4);
    getters[0] = ps4abi_resolve(getter_name(0));
    if (!getters[0]) {
        load_fn load = (load_fn)ps4abi_resolve("sceKernelLoadStartModule");
        if (load) {
            int start = (int)0x5a5aa55au;
            int rc = load("/system/common/lib/libSceRegMgr.sprx", 0, 0, 0, 0, &start);
            ps4abi_note("USER InitVal module load rc %08x start %08x", (unsigned)rc,
                        (unsigned)start);
        }
        getters[0] = ps4abi_resolve(getter_name(0));
    }
    getters[1] = ps4abi_resolve(getter_name(1));
    getters[2] = ps4abi_resolve(getter_name(2));
    error = (error_fn)ps4abi_resolve("__error");
    ps4abi_record("ut", "seq %u ready int %d str %d bin %d errno %d",
                  seq++, getters[0] != 0, getters[1] != 0, getters[2] != 0, error != 0);
    calls += sample(seq++, &control, getters[0], error);
    keys++;
    for (i = 0; i < MAIN_FIELDS; i++) {
        const struct key *key = &template_keys[i];
        calls += sample(seq++, key, getters[key->type], error);
        keys++;
    }
    for (i = 0; i < sizeof extra_keys / sizeof extra_keys[0]; i++) {
        const struct key *key = &extra_keys[i];
        calls += sample(seq++, key, getters[key->type], error);
        keys++;
    }
    ps4abi_record("ut", "seq %u end keys %u records %u calls %u skipped %u expected %u",
                  seq, keys, seq, calls, count * 4 - calls, count * 4);
}


#![allow(
    dead_code,
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    unused_variables,
    clippy::all
)]
pub const BLE_GAP_EVENT_CONNECT: u32 = 0;
pub const BLE_GAP_EVENT_CONN_UPDATE: u32 = 3;
pub const BLE_GAP_EVENT_CONN_UPDATE_REQ: u32 = 4;
pub const BLE_GAP_EVENT_DISC: u32 = 7;
pub const BLE_GAP_EVENT_DISCONNECT: u32 = 1;
pub const BLE_GAP_EVENT_TERM_FAILURE: u32 = 6;
pub const BLE_GAP_EVENT_DISC_COMPLETE: u32 = 8;
pub const BLE_GAP_EVENT_ENC_CHANGE: u32 = 10;
pub const BLE_GAP_EVENT_L2CAP_UPDATE_REQ: u32 = 5;
pub const BLE_GAP_EVENT_NOTIFY_RX: u32 = 12;
pub const BLE_GAP_EVENT_PASSKEY_ACTION: u32 = 11;
pub const BLE_GAP_EVENT_REPEAT_PAIRING: u32 = 17;
pub const BLE_GAP_INITIAL_CONN_LATENCY: u32 = 0;
pub const BLE_GAP_INITIAL_CONN_MAX_CE_LEN: u32 = 0;
pub const BLE_GAP_INITIAL_CONN_MIN_CE_LEN: u32 = 0;
pub const BLE_GAP_INITIAL_SUPERVISION_TIMEOUT: u32 = 256;
pub const BLE_GAP_REPEAT_PAIRING_IGNORE: u32 = 2;
pub const BLE_GAP_REPEAT_PAIRING_RETRY: u32 = 1;
pub const BLE_HCI_ADV_RPT_EVTYPE_ADV_IND: u32 = 0;
pub const BLE_HCI_ADV_RPT_EVTYPE_DIR_IND: u32 = 1;
pub const BLE_HS_CONN_HANDLE_NONE: u32 = 65535;
pub const BLE_HS_EBUSY: u32 = 15;
pub const BLE_HS_EINVAL: u32 = 3;
pub const BLE_HS_EMSGSIZE: u32 = 4;
pub const BLE_HS_ENOENT: u32 = 5;
pub const BLE_HS_ENOMEM: u32 = 6;
pub const BLE_HS_ENOTCONN: u32 = 7;
pub const BLE_HS_ENOTSUP: u32 = 8;
pub const BLE_HS_ENOTSYNCED: u32 = 22;
pub const BLE_HS_ESTORE_FAIL: u32 = 28;
pub const BLE_HS_IO_KEYBOARD_DISPLAY: u32 = 4;
pub const BLE_OWN_ADDR_PUBLIC: u32 = 0;
pub const BLE_SM_IOACT_DISP: u32 = 3;
pub const BLE_SM_IOACT_INPUT: u32 = 2;
pub const BLE_SM_IOACT_NUMCMP: u32 = 4;
pub const BLE_SM_PAIR_KEY_DIST_ENC: u32 = 1;
pub const BLE_SM_PAIR_KEY_DIST_ID: u32 = 2;
pub const BLE_STORE_GEN_KEY_IRK: u32 = 2;
pub const BLE_STORE_OBJ_TYPE_OUR_SEC: u32 = 1;
pub const BLE_STORE_OBJ_TYPE_PEER_SEC: u32 = 2;
pub type BaseType_t = ::core::ffi::c_int;
pub const MYNEWT_VAL_BLE_ENABLE_CONN_REATTEMPT: u32 = 0;
pub const MYNEWT_VAL_BLE_GATTS: u32 = 1;
pub const MYNEWT_VAL_BLE_MAX_CONNECTIONS: u32 = 4;
pub const MYNEWT_VAL_BLE_STATIC_TO_DYNAMIC: u32 = 0;
pub const MYNEWT_VAL_BLE_EATT_CHAN_NUM: u32 = 0;
pub const MYNEWT_VAL_BLE_GATTC_AUTO_PAIR: u32 = 0;
pub const MYNEWT_VAL_BLE_STORE_MAX_BONDS: u32 = 9;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct QueueDefinition {
    _unused: [u8; 0],
}
impl Default for QueueDefinition {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type QueueHandle_t = *mut QueueDefinition;
pub type TaskFunction_t =
    ::core::option::Option<unsafe extern "C" fn(arg1: *mut ::core::ffi::c_void)>;
pub type TickType_t = u32;
pub type UBaseType_t = ::core::ffi::c_uint;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct __BindgenBitfieldUnit<Storage> {
    storage: Storage,
}
impl<S: AsRef<[u8]> + AsMut<[u8]>> __BindgenBitfieldUnit<S> {
    pub fn get(&self, offset: usize, width: u8) -> u64 {
        (0..usize::from(width)).fold(0, |out, i| {
            out | u64::from((self.storage.as_ref()[(offset + i) / 8] >> ((offset + i) % 8)) & 1)
                << i
        })
    }
    pub fn set(&mut self, offset: usize, width: u8, value: u64) {
        for i in 0..usize::from(width) {
            let byte = &mut self.storage.as_mut()[(offset + i) / 8];
            let mask = 1 << ((offset + i) % 8);
            *byte = (*byte & !mask) | (if value & (1 << i) != 0 { mask } else { 0 });
        }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct __IncompleteArrayField<T>(core::marker::PhantomData<T>, [T; 0]);
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_addr_t {
    pub type_: u8,
    pub val: [u8; 6usize],
}
impl Default for ble_addr_t {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_conn_desc {
    pub sec_state: ble_gap_sec_state,

    pub our_id_addr: ble_addr_t,

    pub peer_id_addr: ble_addr_t,

    pub our_ota_addr: ble_addr_t,

    pub peer_ota_addr: ble_addr_t,

    pub conn_handle: u16,

    pub conn_itvl: u16,

    pub conn_latency: u16,

    pub supervision_timeout: u16,

    pub role: u8,

    pub master_clock_accuracy: u8,
}
impl Default for ble_gap_conn_desc {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_gap_conn_foreach_handle_fn = ::core::option::Option<
    unsafe extern "C" fn(conn_handle: u16, arg: *mut ::core::ffi::c_void) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_conn_params {
    pub scan_itvl: u16,

    pub scan_window: u16,

    pub itvl_min: u16,

    pub itvl_max: u16,

    pub latency: u16,

    pub supervision_timeout: u16,

    pub min_ce_len: u16,

    pub max_ce_len: u16,
}
impl Default for ble_gap_conn_params {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_disc_desc {
    pub event_type: u8,

    pub length_data: u8,

    pub addr: ble_addr_t,

    pub rssi: i8,

    pub data: *const u8,

    pub direct_addr: ble_addr_t,
}
impl Default for ble_gap_disc_desc {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_disc_params {
    pub itvl: u16,

    pub window: u16,

    pub filter_policy: u8,
    pub _bitfield_align_1: [u8; 0],
    pub _bitfield_1: __BindgenBitfieldUnit<[u8; 1usize]>,
}
impl Default for ble_gap_disc_params {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
impl ble_gap_disc_params {
    pub fn set_filter_duplicates(&mut self, val: u8) {
        unsafe {
            let val: u8 = ::core::mem::transmute(val);
            self._bitfield_1.set(2usize, 1u8, val as u64)
        }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event {
    pub type_: u8,
    pub __bindgen_anon_1: ble_gap_event__bindgen_ty_1,
}
impl Default for ble_gap_event {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub union ble_gap_event__bindgen_ty_1 {
    pub connect: ble_gap_event__bindgen_ty_1__bindgen_ty_1,
    pub link_estab: ble_gap_event__bindgen_ty_1__bindgen_ty_2,
    pub disconnect: ble_gap_event__bindgen_ty_1__bindgen_ty_3,

    pub disc: ble_gap_disc_desc,
    pub disc_complete: ble_gap_event__bindgen_ty_1__bindgen_ty_4,
    pub adv_complete: ble_gap_event__bindgen_ty_1__bindgen_ty_5,
    pub conn_update: ble_gap_event__bindgen_ty_1__bindgen_ty_6,
    pub conn_update_req: ble_gap_event__bindgen_ty_1__bindgen_ty_7,
    pub term_failure: ble_gap_event__bindgen_ty_1__bindgen_ty_8,
    pub enc_change: ble_gap_event__bindgen_ty_1__bindgen_ty_9,
    pub passkey: ble_gap_event__bindgen_ty_1__bindgen_ty_10,
    pub notify_rx: ble_gap_event__bindgen_ty_1__bindgen_ty_11,
    pub notify_tx: ble_gap_event__bindgen_ty_1__bindgen_ty_12,
    pub subscribe: ble_gap_event__bindgen_ty_1__bindgen_ty_13,
    pub mtu: ble_gap_event__bindgen_ty_1__bindgen_ty_14,
    pub identity_resolved: ble_gap_event__bindgen_ty_1__bindgen_ty_15,

    pub repeat_pairing: ble_gap_repeat_pairing,
    pub phy_updated: ble_gap_event__bindgen_ty_1__bindgen_ty_16,
    pub pairing_complete: ble_gap_event__bindgen_ty_1__bindgen_ty_17,
    pub authorize: ble_gap_event__bindgen_ty_1__bindgen_ty_18,
    pub dtm_state: ble_gap_event__bindgen_ty_1__bindgen_ty_19,
    pub data_len_chg: ble_gap_event__bindgen_ty_1__bindgen_ty_20,
    pub rd_all_rem_feat: ble_gap_event__bindgen_ty_1__bindgen_ty_21,
}
impl Default for ble_gap_event__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_1 {
    pub status: ::core::ffi::c_int,

    pub conn_handle: u16,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_10 {
    pub params: ble_gap_passkey_params,

    pub conn_handle: u16,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_10 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_11 {
    pub om: *mut os_mbuf,

    pub attr_handle: u16,

    pub conn_handle: u16,
    pub _bitfield_align_1: [u8; 0],
    pub _bitfield_1: __BindgenBitfieldUnit<[u8; 1usize]>,
    pub __bindgen_padding_0: [u8; 3usize],
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_11 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_12 {
    pub status: ::core::ffi::c_int,

    pub conn_handle: u16,

    pub attr_handle: u16,
    pub _bitfield_align_1: [u8; 0],
    pub _bitfield_1: __BindgenBitfieldUnit<[u8; 1usize]>,
    pub __bindgen_padding_0: [u8; 3usize],
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_12 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_13 {
    pub conn_handle: u16,

    pub attr_handle: u16,

    pub reason: u8,
    pub _bitfield_align_1: [u8; 0],
    pub _bitfield_1: __BindgenBitfieldUnit<[u8; 1usize]>,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_13 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_14 {
    pub conn_handle: u16,

    pub channel_id: u16,
    pub value: u16,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_14 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_15 {
    pub conn_handle: u16,

    pub peer_id_addr: ble_addr_t,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_15 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_16 {
    pub status: ::core::ffi::c_int,
    pub conn_handle: u16,

    pub tx_phy: u8,
    pub rx_phy: u8,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_16 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_17 {
    pub status: ::core::ffi::c_int,

    pub conn_handle: u16,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_17 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_18 {
    pub conn_handle: u16,
    pub attr_handle: u16,
    pub is_read: ::core::ffi::c_int,
    pub out_response: ::core::ffi::c_int,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_18 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_19 {
    pub status: u8,
    pub update_evt: u8,
    pub num_pkt: u16,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_19 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_2 {
    pub status: ::core::ffi::c_int,

    pub conn_handle: u16,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_2 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_20 {
    pub conn_handle: u16,
    pub max_tx_octets: u16,
    pub max_tx_time: u16,
    pub max_rx_octets: u16,
    pub max_rx_time: u16,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_20 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_21 {
    pub status: u8,

    pub conn_handle: u16,

    pub max_remote_page: u8,

    pub max_valid_page: u8,

    pub le_features: [u8; 248usize],
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_21 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_3 {
    pub reason: ::core::ffi::c_int,

    pub conn: ble_gap_conn_desc,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_3 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_4 {
    pub reason: ::core::ffi::c_int,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_4 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_5 {
    pub reason: ::core::ffi::c_int,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_5 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_6 {
    pub status: ::core::ffi::c_int,

    pub conn_handle: u16,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_6 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_7 {
    pub peer_params: *const ble_gap_upd_params,

    pub self_params: *mut ble_gap_upd_params,

    pub conn_handle: u16,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_7 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_8 {
    pub status: ::core::ffi::c_int,

    pub conn_handle: u16,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_8 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_event__bindgen_ty_1__bindgen_ty_9 {
    pub status: ::core::ffi::c_int,

    pub conn_handle: u16,
}
impl Default for ble_gap_event__bindgen_ty_1__bindgen_ty_9 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_gap_event_fn = ::core::option::Option<
    unsafe extern "C" fn(
        event: *mut ble_gap_event,
        arg: *mut ::core::ffi::c_void,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_passkey_params {
    pub action: u8,

    pub numcmp: u32,
}
impl Default for ble_gap_passkey_params {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_repeat_pairing {
    pub conn_handle: u16,

    pub cur_key_size: u8,
    pub _bitfield_align_1: [u8; 0],
    pub _bitfield_1: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub new_key_size: u8,
    pub _bitfield_align_2: [u8; 0],
    pub _bitfield_2: __BindgenBitfieldUnit<[u8; 1usize]>,
}
impl Default for ble_gap_repeat_pairing {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_sec_state {
    pub _bitfield_align_1: [u8; 0],
    pub _bitfield_1: __BindgenBitfieldUnit<[u8; 2usize]>,
    pub __bindgen_padding_0: u16,
}
impl Default for ble_gap_sec_state {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
impl ble_gap_sec_state {
    pub fn encrypted(&self) -> ::core::ffi::c_uint {
        unsafe { ::core::mem::transmute(self._bitfield_1.get(0usize, 1u8) as u32) }
    }
    pub fn authenticated(&self) -> ::core::ffi::c_uint {
        unsafe { ::core::mem::transmute(self._bitfield_1.get(1usize, 1u8) as u32) }
    }
    pub fn set_authenticated(&mut self, val: ::core::ffi::c_uint) {
        unsafe {
            let val: u32 = ::core::mem::transmute(val);
            self._bitfield_1.set(1usize, 1u8, val as u64)
        }
    }
    pub fn bonded(&self) -> ::core::ffi::c_uint {
        unsafe { ::core::mem::transmute(self._bitfield_1.get(2usize, 1u8) as u32) }
    }
    pub fn key_size(&self) -> ::core::ffi::c_uint {
        unsafe { ::core::mem::transmute(self._bitfield_1.get(3usize, 5u8) as u32) }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gap_upd_params {
    pub itvl_min: u16,

    pub itvl_max: u16,

    pub latency: u16,

    pub supervision_timeout: u16,

    pub min_ce_len: u16,

    pub max_ce_len: u16,
}
impl Default for ble_gap_upd_params {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_access_ctxt {
    pub op: u8,

    pub om: *mut os_mbuf,
    pub __bindgen_anon_1: ble_gatt_access_ctxt__bindgen_ty_1,

    pub offset: u16,
}
impl Default for ble_gatt_access_ctxt {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub union ble_gatt_access_ctxt__bindgen_ty_1 {
    pub chr: *const ble_gatt_chr_def,

    pub dsc: *const ble_gatt_dsc_def,
}
impl Default for ble_gatt_access_ctxt__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_gatt_access_fn = ::core::option::Option<
    unsafe extern "C" fn(
        conn_handle: u16,
        attr_handle: u16,
        ctxt: *mut ble_gatt_access_ctxt,
        arg: *mut ::core::ffi::c_void,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_attr {
    pub handle: u16,

    pub offset: u16,

    pub om: *mut os_mbuf,
}
impl Default for ble_gatt_attr {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_gatt_attr_fn = ::core::option::Option<
    unsafe extern "C" fn(
        conn_handle: u16,
        error: *const ble_gatt_error,
        attr: *mut ble_gatt_attr,
        arg: *mut ::core::ffi::c_void,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_chr {
    pub def_handle: u16,

    pub val_handle: u16,

    pub properties: u8,

    pub uuid: ble_uuid_any_t,
}
impl Default for ble_gatt_chr {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_chr_def {
    pub uuid: *const ble_uuid_t,

    pub access_cb: ble_gatt_access_fn,

    pub arg: *mut ::core::ffi::c_void,

    pub descriptors: *mut ble_gatt_dsc_def,

    pub flags: ble_gatt_chr_flags,

    pub min_key_size: u8,

    pub val_handle: *mut u16,

    pub cpfd: *mut ble_gatt_cpfd,
}
impl Default for ble_gatt_chr_def {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_gatt_chr_flags = u32;
pub type ble_gatt_chr_fn = ::core::option::Option<
    unsafe extern "C" fn(
        conn_handle: u16,
        error: *const ble_gatt_error,
        chr: *const ble_gatt_chr,
        arg: *mut ::core::ffi::c_void,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_cpfd {
    pub format: u8,

    pub exponent: i8,

    pub unit: u16,

    pub name_space: u8,

    pub description: u16,
}
impl Default for ble_gatt_cpfd {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_gatt_disc_svc_fn = ::core::option::Option<
    unsafe extern "C" fn(
        conn_handle: u16,
        error: *const ble_gatt_error,
        service: *const ble_gatt_svc,
        arg: *mut ::core::ffi::c_void,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_dsc {
    pub handle: u16,

    pub uuid: ble_uuid_any_t,
}
impl Default for ble_gatt_dsc {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_dsc_def {
    pub uuid: *const ble_uuid_t,

    pub att_flags: u8,

    pub min_key_size: u8,

    pub access_cb: ble_gatt_access_fn,

    pub arg: *mut ::core::ffi::c_void,
}
impl Default for ble_gatt_dsc_def {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_gatt_dsc_fn = ::core::option::Option<
    unsafe extern "C" fn(
        conn_handle: u16,
        error: *const ble_gatt_error,
        chr_val_handle: u16,
        dsc: *const ble_gatt_dsc,
        arg: *mut ::core::ffi::c_void,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_error {
    pub status: u16,

    pub att_handle: u16,
}
impl Default for ble_gatt_error {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_gatt_mtu_fn = ::core::option::Option<
    unsafe extern "C" fn(
        conn_handle: u16,
        error: *const ble_gatt_error,
        mtu: u16,
        arg: *mut ::core::ffi::c_void,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_register_ctxt {
    pub op: u8,
    pub __bindgen_anon_1: ble_gatt_register_ctxt__bindgen_ty_1,
}
impl Default for ble_gatt_register_ctxt {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub union ble_gatt_register_ctxt__bindgen_ty_1 {
    pub svc: ble_gatt_register_ctxt__bindgen_ty_1__bindgen_ty_1,
    pub chr: ble_gatt_register_ctxt__bindgen_ty_1__bindgen_ty_2,
    pub dsc: ble_gatt_register_ctxt__bindgen_ty_1__bindgen_ty_3,
}
impl Default for ble_gatt_register_ctxt__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_register_ctxt__bindgen_ty_1__bindgen_ty_1 {
    pub handle: u16,

    pub svc_def: *const ble_gatt_svc_def,
}
impl Default for ble_gatt_register_ctxt__bindgen_ty_1__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_register_ctxt__bindgen_ty_1__bindgen_ty_2 {
    pub def_handle: u16,

    pub val_handle: u16,

    pub chr_def: *const ble_gatt_chr_def,

    pub svc_def: *const ble_gatt_svc_def,
}
impl Default for ble_gatt_register_ctxt__bindgen_ty_1__bindgen_ty_2 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_register_ctxt__bindgen_ty_1__bindgen_ty_3 {
    pub handle: u16,

    pub dsc_def: *const ble_gatt_dsc_def,

    pub chr_def: *const ble_gatt_chr_def,

    pub svc_def: *const ble_gatt_svc_def,
}
impl Default for ble_gatt_register_ctxt__bindgen_ty_1__bindgen_ty_3 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_gatt_register_fn = ::core::option::Option<
    unsafe extern "C" fn(ctxt: *mut ble_gatt_register_ctxt, arg: *mut ::core::ffi::c_void),
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_svc {
    pub start_handle: u16,

    pub end_handle: u16,

    pub uuid: ble_uuid_any_t,
}
impl Default for ble_gatt_svc {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_gatt_svc_def {
    pub type_: u8,

    pub uuid: *const ble_uuid_t,

    pub includes: *mut *const ble_gatt_svc_def,

    pub characteristics: *const ble_gatt_chr_def,
}
impl Default for ble_gatt_svc_def {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_hs_adv_fields {
    pub flags: u8,

    pub uuids16: *const ble_uuid16_t,
    pub num_uuids16: u8,
    pub _bitfield_align_1: [u8; 0],
    pub _bitfield_1: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub uuids32: *const ble_uuid32_t,
    pub num_uuids32: u8,
    pub _bitfield_align_2: [u8; 0],
    pub _bitfield_2: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub uuids128: *const ble_uuid128_t,
    pub num_uuids128: u8,
    pub _bitfield_align_3: [u8; 0],
    pub _bitfield_3: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub name: *const u8,
    pub name_len: u8,
    pub _bitfield_align_4: [u8; 0],
    pub _bitfield_4: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub tx_pwr_lvl: i8,
    pub _bitfield_align_5: [u8; 0],
    pub _bitfield_5: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub slave_itvl_range: *const u8,

    pub sm_tk_value: *const u8,
    pub _bitfield_align_6: [u8; 0],
    pub _bitfield_6: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub sm_oob_flag: u8,
    pub _bitfield_align_7: [u8; 0],
    pub _bitfield_7: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub sol_uuids16: *const ble_uuid16_t,
    pub sol_num_uuids16: u8,

    pub sol_uuids128: *const ble_uuid128_t,
    pub sol_num_uuids128: u8,

    pub svc_data_uuid16: *const u8,
    pub svc_data_uuid16_len: u8,

    pub public_tgt_addr: *const u8,
    pub num_public_tgt_addrs: u8,

    pub random_tgt_addr: *const u8,
    pub num_random_tgt_addrs: u8,

    pub appearance: u16,
    pub _bitfield_align_8: [u8; 0],
    pub _bitfield_8: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub adv_itvl: u16,
    pub _bitfield_align_9: [u8; 0],
    pub _bitfield_9: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub device_addr: *const u8,
    pub device_addr_type: ::core::ffi::c_uint,
    pub _bitfield_align_10: [u8; 0],
    pub _bitfield_10: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub sol_uuids32: *const ble_uuid32_t,
    pub sol_num_uuids32: u8,

    pub le_role: u8,
    pub _bitfield_align_11: [u8; 0],
    pub _bitfield_11: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub svc_data_uuid32: *const u8,
    pub svc_data_uuid32_len: u8,

    pub svc_data_uuid128: *const u8,
    pub svc_data_uuid128_len: u8,

    pub uri: *const u8,
    pub uri_len: u8,

    pub le_supp_feat: [u8; 6usize],
    pub le_supp_feat_is_present: ::core::ffi::c_uint,

    pub adv_itvl_long: u32,
    pub _bitfield_align_12: [u8; 0],
    pub _bitfield_12: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub mfg_data: *const u8,
    pub mfg_data_len: u8,
}
impl Default for ble_hs_adv_fields {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
impl ble_hs_adv_fields {
    pub fn appearance_is_present(&self) -> ::core::ffi::c_uint {
        unsafe { ::core::mem::transmute(self._bitfield_8.get(0usize, 1u8) as u32) }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_hs_cfg {
    pub gatts_register_cb: ble_gatt_register_fn,

    pub gatts_register_arg: *mut ::core::ffi::c_void,

    pub sm_io_cap: u8,
    pub _bitfield_align_1: [u8; 0],
    pub _bitfield_1: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub sm_sec_lvl: u8,
    pub _bitfield_align_2: [u8; 0],
    pub _bitfield_2: __BindgenBitfieldUnit<[u8; 1usize]>,

    pub eatt: u8,

    pub sm_our_key_dist: u8,

    pub sm_their_key_dist: u8,

    pub gatt_use_cache: u8,

    pub reset_cb: ble_hs_reset_fn,

    pub sync_cb: ble_hs_sync_fn,

    pub store_gen_key_cb: ble_store_gen_key_fn,

    pub store_read_cb: ble_store_read_fn,

    pub store_write_cb: ble_store_write_fn,

    pub store_delete_cb: ble_store_delete_fn,

    pub store_status_cb: ble_store_status_fn,

    pub store_status_arg: *mut ::core::ffi::c_void,
}
impl Default for ble_hs_cfg {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
impl ble_hs_cfg {
    pub fn set_sm_bonding(&mut self, val: ::core::ffi::c_uint) {
        unsafe {
            let val: u32 = ::core::mem::transmute(val);
            self._bitfield_1.set(1usize, 1u8, val as u64)
        }
    }
    pub fn set_sm_sc(&mut self, val: ::core::ffi::c_uint) {
        unsafe {
            let val: u32 = ::core::mem::transmute(val);
            self._bitfield_1.set(3usize, 1u8, val as u64)
        }
    }
}
pub type ble_hs_reset_fn = ::core::option::Option<unsafe extern "C" fn(reason: ::core::ffi::c_int)>;
pub type ble_hs_sync_fn = ::core::option::Option<unsafe extern "C" fn()>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_npl_callout {
    pub co: *mut ::core::ffi::c_void,
}
impl Default for ble_npl_callout {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_npl_error_t = i32;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_npl_event {
    pub event: *mut ::core::ffi::c_void,
}
impl Default for ble_npl_event {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_npl_event_fn = ::core::option::Option<unsafe extern "C" fn(ev: *mut ble_npl_event)>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_npl_eventq {
    pub eventq: *mut ::core::ffi::c_void,
}
impl Default for ble_npl_eventq {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_npl_mutex {
    pub mutex: *mut ::core::ffi::c_void,
}
impl Default for ble_npl_mutex {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_npl_sem {
    pub sem: *mut ::core::ffi::c_void,
}
impl Default for ble_npl_sem {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_npl_time_t = u32;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_sm_io {
    pub action: u8,
    pub __bindgen_anon_1: ble_sm_io__bindgen_ty_1,
}
impl Default for ble_sm_io {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub union ble_sm_io__bindgen_ty_1 {
    pub passkey: u32,
    pub oob: [u8; 16usize],
    pub numcmp_accept: u8,
    pub oob_sc_data: ble_sm_io__bindgen_ty_1__bindgen_ty_1,
}
impl Default for ble_sm_io__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_sm_io__bindgen_ty_1__bindgen_ty_1 {
    pub local: *mut ble_sm_sc_oob_data,
    pub remote: *mut ble_sm_sc_oob_data,
}
impl Default for ble_sm_io__bindgen_ty_1__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_sm_sc_oob_data {
    pub r: [u8; 16usize],

    pub c: [u8; 16usize],
}
impl Default for ble_sm_sc_oob_data {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_store_delete_fn = ::core::option::Option<
    unsafe extern "C" fn(
        obj_type: ::core::ffi::c_int,
        key: *const ble_store_key,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_gen_key {
    pub __bindgen_anon_1: ble_store_gen_key__bindgen_ty_1,
    pub ediv: u16,
    pub rand: u64,
}
impl Default for ble_store_gen_key {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub union ble_store_gen_key__bindgen_ty_1 {
    pub ltk_periph: [u8; 16usize],
    pub irk: [u8; 16usize],
    pub csrk: [u8; 16usize],
}
impl Default for ble_store_gen_key__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_store_gen_key_fn = ::core::option::Option<
    unsafe extern "C" fn(
        key: u8,
        gen_key: *mut ble_store_gen_key,
        conn_handle: u16,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub union ble_store_key {
    pub sec: ble_store_key_sec,
    pub cccd: ble_store_key_cccd,
    pub rpa_rec: ble_store_key_rpa_rec,
    pub local_irk: ble_store_key_local_irk,
    pub csfc: ble_store_key_csfc,
}
impl Default for ble_store_key {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_key_cccd {
    pub peer_addr: ble_addr_t,

    pub chr_val_handle: u16,

    pub idx: u8,
}
impl Default for ble_store_key_cccd {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_key_csfc {
    pub peer_addr: ble_addr_t,

    pub idx: u8,
}
impl Default for ble_store_key_csfc {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_key_local_irk {
    pub addr: ble_addr_t,
    pub idx: u8,
}
impl Default for ble_store_key_local_irk {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_key_rpa_rec {
    pub peer_rpa_addr: ble_addr_t,
    pub idx: u8,
}
impl Default for ble_store_key_rpa_rec {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_key_sec {
    pub peer_addr: ble_addr_t,

    pub idx: u8,
}
impl Default for ble_store_key_sec {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_store_read_fn = ::core::option::Option<
    unsafe extern "C" fn(
        obj_type: ::core::ffi::c_int,
        key: *const ble_store_key,
        dst: *mut ble_store_value,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_status_event {
    pub event_code: ::core::ffi::c_int,
    pub __bindgen_anon_1: ble_store_status_event__bindgen_ty_1,
}
impl Default for ble_store_status_event {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub union ble_store_status_event__bindgen_ty_1 {
    pub overflow: ble_store_status_event__bindgen_ty_1__bindgen_ty_1,
    pub full: ble_store_status_event__bindgen_ty_1__bindgen_ty_2,
}
impl Default for ble_store_status_event__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_status_event__bindgen_ty_1__bindgen_ty_1 {
    pub obj_type: ::core::ffi::c_int,

    pub value: *const ble_store_value,
}
impl Default for ble_store_status_event__bindgen_ty_1__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_status_event__bindgen_ty_1__bindgen_ty_2 {
    pub obj_type: ::core::ffi::c_int,

    pub conn_handle: u16,
}
impl Default for ble_store_status_event__bindgen_ty_1__bindgen_ty_2 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type ble_store_status_fn = ::core::option::Option<
    unsafe extern "C" fn(
        event: *mut ble_store_status_event,
        arg: *mut ::core::ffi::c_void,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub union ble_store_value {
    pub sec: ble_store_value_sec,
    pub cccd: ble_store_value_cccd,
    pub rpa_rec: ble_store_value_rpa_rec,
    pub local_irk: ble_store_value_local_irk,
    pub csfc: ble_store_value_csfc,
}
impl Default for ble_store_value {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_value_cccd {
    pub peer_addr: ble_addr_t,
    pub chr_val_handle: u16,
    pub flags: u16,
    pub _bitfield_align_1: [u8; 0],
    pub _bitfield_1: __BindgenBitfieldUnit<[u8; 1usize]>,
    pub __bindgen_padding_0: [u8; 3usize],
}
impl Default for ble_store_value_cccd {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_value_csfc {
    pub peer_addr: ble_addr_t,
    pub csfc: [u8; 1usize],
}
impl Default for ble_store_value_csfc {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_value_local_irk {
    pub addr: ble_addr_t,
    pub irk: [u8; 16usize],
}
impl Default for ble_store_value_local_irk {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_value_rpa_rec {
    pub peer_rpa_addr: ble_addr_t,
    pub peer_addr: ble_addr_t,
}
impl Default for ble_store_value_rpa_rec {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_store_value_sec {
    pub peer_addr: ble_addr_t,
    pub bond_count: u16,
    pub key_size: u8,
    pub ediv: u16,
    pub rand_num: u64,
    pub ltk: [u8; 16usize],
    pub _bitfield_align_1: [u8; 0],
    pub _bitfield_1: __BindgenBitfieldUnit<[u8; 1usize]>,
    pub irk: [u8; 16usize],
    pub _bitfield_align_2: [u8; 0],
    pub _bitfield_2: __BindgenBitfieldUnit<[u8; 1usize]>,
    pub csrk: [u8; 16usize],
    pub _bitfield_align_3: [u8; 0],
    pub _bitfield_3: __BindgenBitfieldUnit<[u8; 1usize]>,
    pub sign_counter: u32,
    pub _bitfield_align_4: [u8; 0],
    pub _bitfield_4: __BindgenBitfieldUnit<[u8; 1usize]>,
    pub __bindgen_padding_0: [u8; 7usize],
}
impl Default for ble_store_value_sec {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
impl ble_store_value_sec {
    pub fn ltk_present(&self) -> u8 {
        unsafe { ::core::mem::transmute(self._bitfield_1.get(0usize, 1u8) as u8) }
    }
    pub fn set_ltk_present(&mut self, val: u8) {
        unsafe {
            let val: u8 = ::core::mem::transmute(val);
            self._bitfield_1.set(0usize, 1u8, val as u64)
        }
    }
    pub fn irk_present(&self) -> u8 {
        unsafe { ::core::mem::transmute(self._bitfield_2.get(0usize, 1u8) as u8) }
    }
    pub fn set_irk_present(&mut self, val: u8) {
        unsafe {
            let val: u8 = ::core::mem::transmute(val);
            self._bitfield_2.set(0usize, 1u8, val as u64)
        }
    }
    pub fn csrk_present(&self) -> u8 {
        unsafe { ::core::mem::transmute(self._bitfield_3.get(0usize, 1u8) as u8) }
    }
    pub fn set_csrk_present(&mut self, val: u8) {
        unsafe {
            let val: u8 = ::core::mem::transmute(val);
            self._bitfield_3.set(0usize, 1u8, val as u64)
        }
    }
    pub fn authenticated(&self) -> ::core::ffi::c_uint {
        unsafe { ::core::mem::transmute(self._bitfield_4.get(0usize, 1u8) as u32) }
    }
    pub fn set_authenticated(&mut self, val: ::core::ffi::c_uint) {
        unsafe {
            let val: u32 = ::core::mem::transmute(val);
            self._bitfield_4.set(0usize, 1u8, val as u64)
        }
    }
    pub fn sc(&self) -> u8 {
        unsafe { ::core::mem::transmute(self._bitfield_4.get(1usize, 1u8) as u8) }
    }
    pub fn set_sc(&mut self, val: u8) {
        unsafe {
            let val: u8 = ::core::mem::transmute(val);
            self._bitfield_4.set(1usize, 1u8, val as u64)
        }
    }
}
pub type ble_store_write_fn = ::core::option::Option<
    unsafe extern "C" fn(
        obj_type: ::core::ffi::c_int,
        val: *const ble_store_value,
    ) -> ::core::ffi::c_int,
>;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_uuid128_t {
    pub u: ble_uuid_t,

    pub value: [u8; 16usize],
}
impl Default for ble_uuid128_t {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_uuid16_t {
    pub u: ble_uuid_t,

    pub value: u16,
}
impl Default for ble_uuid16_t {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_uuid32_t {
    pub u: ble_uuid_t,

    pub value: u32,
}
impl Default for ble_uuid32_t {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub union ble_uuid_any_t {
    pub u: ble_uuid_t,

    pub u16_: ble_uuid16_t,

    pub u32_: ble_uuid32_t,

    pub u128_: ble_uuid128_t,
}
impl Default for ble_uuid_any_t {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ble_uuid_t {
    pub type_: u8,
}
impl Default for ble_uuid_t {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub type esp_err_t = ::core::ffi::c_int;
#[repr(C)]
#[derive(Copy, Clone)]
pub struct npl_funcs_t {
    pub p_ble_npl_os_started: ::core::option::Option<unsafe extern "C" fn() -> bool>,
    pub p_ble_npl_get_current_task_id:
        ::core::option::Option<unsafe extern "C" fn() -> *mut ::core::ffi::c_void>,
    pub p_ble_npl_eventq_init:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_eventq)>,
    pub p_ble_npl_eventq_deinit:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_eventq)>,
    pub p_ble_npl_eventq_get: ::core::option::Option<
        unsafe extern "C" fn(arg1: *mut ble_npl_eventq, arg2: ble_npl_time_t) -> *mut ble_npl_event,
    >,
    pub p_ble_npl_eventq_put: ::core::option::Option<
        unsafe extern "C" fn(arg1: *mut ble_npl_eventq, arg2: *mut ble_npl_event),
    >,
    pub p_ble_npl_eventq_remove: ::core::option::Option<
        unsafe extern "C" fn(arg1: *mut ble_npl_eventq, arg2: *mut ble_npl_event),
    >,
    pub p_ble_npl_event_run: ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_event)>,
    pub p_ble_npl_eventq_is_empty:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_eventq) -> bool>,
    pub p_ble_npl_event_init: ::core::option::Option<
        unsafe extern "C" fn(
            arg1: *mut ble_npl_event,
            arg2: ble_npl_event_fn,
            arg3: *mut ::core::ffi::c_void,
        ),
    >,
    pub p_ble_npl_event_deinit:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_event)>,
    pub p_ble_npl_event_reset:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_event)>,
    pub p_ble_npl_event_is_queued:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_event) -> bool>,
    pub p_ble_npl_event_get_arg: ::core::option::Option<
        unsafe extern "C" fn(arg1: *mut ble_npl_event) -> *mut ::core::ffi::c_void,
    >,
    pub p_ble_npl_event_set_arg: ::core::option::Option<
        unsafe extern "C" fn(arg1: *mut ble_npl_event, arg2: *mut ::core::ffi::c_void),
    >,
    pub p_ble_npl_mutex_init:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_mutex) -> ble_npl_error_t>,
    pub p_ble_npl_mutex_deinit:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_mutex) -> ble_npl_error_t>,
    pub p_ble_npl_mutex_pend: ::core::option::Option<
        unsafe extern "C" fn(arg1: *mut ble_npl_mutex, arg2: ble_npl_time_t) -> ble_npl_error_t,
    >,
    pub p_ble_npl_mutex_release:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_mutex) -> ble_npl_error_t>,
    pub p_ble_npl_sem_init: ::core::option::Option<
        unsafe extern "C" fn(arg1: *mut ble_npl_sem, arg2: u16) -> ble_npl_error_t,
    >,
    pub p_ble_npl_sem_deinit:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_sem) -> ble_npl_error_t>,
    pub p_ble_npl_sem_pend: ::core::option::Option<
        unsafe extern "C" fn(arg1: *mut ble_npl_sem, arg2: ble_npl_time_t) -> ble_npl_error_t,
    >,
    pub p_ble_npl_sem_release:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_sem) -> ble_npl_error_t>,
    pub p_ble_npl_sem_get_count:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_sem) -> u16>,
    pub p_ble_npl_callout_init: ::core::option::Option<
        unsafe extern "C" fn(
            arg1: *mut ble_npl_callout,
            arg2: *mut ble_npl_eventq,
            arg3: ble_npl_event_fn,
            arg4: *mut ::core::ffi::c_void,
        ) -> ::core::ffi::c_int,
    >,
    pub p_ble_npl_callout_reset: ::core::option::Option<
        unsafe extern "C" fn(arg1: *mut ble_npl_callout, arg2: ble_npl_time_t) -> ble_npl_error_t,
    >,
    pub p_ble_npl_callout_stop:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_callout)>,
    pub p_ble_npl_callout_deinit:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_callout)>,
    pub p_ble_npl_callout_mem_reset:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_callout)>,
    pub p_ble_npl_callout_is_active:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_callout) -> bool>,
    pub p_ble_npl_callout_get_ticks:
        ::core::option::Option<unsafe extern "C" fn(arg1: *mut ble_npl_callout) -> ble_npl_time_t>,
    pub p_ble_npl_callout_remaining_ticks: ::core::option::Option<
        unsafe extern "C" fn(arg1: *mut ble_npl_callout, arg2: ble_npl_time_t) -> u32,
    >,
    pub p_ble_npl_callout_set_arg: ::core::option::Option<
        unsafe extern "C" fn(arg1: *mut ble_npl_callout, arg2: *mut ::core::ffi::c_void),
    >,
    pub p_ble_npl_time_get: ::core::option::Option<unsafe extern "C" fn() -> u32>,
    pub p_ble_npl_time_ms_to_ticks: ::core::option::Option<
        unsafe extern "C" fn(ms: u32, arg1: *mut ble_npl_time_t) -> ble_npl_error_t,
    >,
    pub p_ble_npl_time_ticks_to_ms: ::core::option::Option<
        unsafe extern "C" fn(arg1: ble_npl_time_t, arg2: *mut u32) -> ble_npl_error_t,
    >,
    pub p_ble_npl_time_ms_to_ticks32:
        ::core::option::Option<unsafe extern "C" fn(arg1: u32) -> ble_npl_time_t>,
    pub p_ble_npl_time_ticks_to_ms32:
        ::core::option::Option<unsafe extern "C" fn(arg1: ble_npl_time_t) -> u32>,
    pub p_ble_npl_time_delay: ::core::option::Option<unsafe extern "C" fn(arg1: ble_npl_time_t)>,
    pub p_ble_npl_hw_set_isr:
        ::core::option::Option<unsafe extern "C" fn(arg1: ::core::ffi::c_int, arg2: u32)>,
    pub p_ble_npl_hw_enter_critical: ::core::option::Option<unsafe extern "C" fn() -> u32>,
    pub p_ble_npl_hw_exit_critical: ::core::option::Option<unsafe extern "C" fn(arg1: u32)>,
    pub p_ble_npl_get_time_forever: ::core::option::Option<unsafe extern "C" fn() -> u32>,
    pub p_ble_npl_hw_is_in_critical: ::core::option::Option<unsafe extern "C" fn() -> u8>,
}
impl Default for npl_funcs_t {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct os_mbuf {
    pub om_data: *mut u8,

    pub om_flags: u8,

    pub om_pkthdr_len: u8,

    pub om_len: u16,

    pub om_omp: *mut os_mbuf_pool,
    pub om_next: os_mbuf__bindgen_ty_1,

    pub om_databuf: __IncompleteArrayField<u8>,
}
impl Default for os_mbuf {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct os_mbuf__bindgen_ty_1 {
    pub sle_next: *mut os_mbuf,
}
impl Default for os_mbuf__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct os_mbuf_pkthdr {
    pub omp_len: u16,

    pub omp_flags: u16,
    pub omp_next: os_mbuf_pkthdr__bindgen_ty_1,
}
impl Default for os_mbuf_pkthdr {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct os_mbuf_pkthdr__bindgen_ty_1 {
    pub stqe_next: *mut os_mbuf_pkthdr,
}
impl Default for os_mbuf_pkthdr__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct os_mbuf_pool {
    pub omp_databuf_len: u16,

    pub omp_pool: *mut os_mempool,
    pub omp_next: os_mbuf_pool__bindgen_ty_1,
}
impl Default for os_mbuf_pool {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct os_mbuf_pool__bindgen_ty_1 {
    pub stqe_next: *mut os_mbuf_pool,
}
impl Default for os_mbuf_pool__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct os_memblock {
    pub mb_next: os_memblock__bindgen_ty_1,
}
impl Default for os_memblock {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct os_memblock__bindgen_ty_1 {
    pub sle_next: *mut os_memblock,
}
impl Default for os_memblock__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct os_mempool {
    pub mp_block_size: u32,

    pub mp_num_blocks: u16,

    pub mp_num_free: u16,

    pub mp_min_free: u16,

    pub mp_flags: u8,

    pub mp_membuf_addr: u32,
    pub mp_list: os_mempool__bindgen_ty_1,
    pub __bindgen_anon_1: os_mempool__bindgen_ty_2,

    pub name: *const ::core::ffi::c_char,
}
impl Default for os_mempool {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct os_mempool__bindgen_ty_1 {
    pub stqe_next: *mut os_mempool,
}
impl Default for os_mempool__bindgen_ty_1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct os_mempool__bindgen_ty_2 {
    pub slh_first: *mut os_memblock,
}
impl Default for os_mempool__bindgen_ty_2 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}
pub unsafe fn ble_att_set_preferred_mtu(mtu: u16) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_att_set_preferred_mtu(mtu) }
}
pub unsafe fn ble_gap_conn_active() -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gap_conn_active() }
}
pub unsafe fn ble_gap_conn_cancel() -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gap_conn_cancel() }
}
pub unsafe fn ble_gap_conn_find(
    handle: u16,
    out_desc: *mut ble_gap_conn_desc,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gap_conn_find(handle, out_desc) }
}
pub unsafe fn ble_gap_conn_find_by_addr(
    addr: *const ble_addr_t,
    out_desc: *mut ble_gap_conn_desc,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gap_conn_find_by_addr(addr, out_desc) }
}
pub unsafe fn ble_gap_conn_foreach_handle(
    arg1: ble_gap_conn_foreach_handle_fn,
    arg2: *mut ::core::ffi::c_void,
) {
    unsafe { crate::mock::ble_gap_conn_foreach_handle(arg1, arg2) }
}
pub unsafe fn ble_gap_connect(
    own_addr_type: u8,
    peer_addr: *const ble_addr_t,
    duration_ms: i32,
    params: *const ble_gap_conn_params,
    cb: ble_gap_event_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe {
        crate::mock::ble_gap_connect(own_addr_type, peer_addr, duration_ms, params, cb, cb_arg)
    }
}
pub unsafe fn ble_gap_disc(
    own_addr_type: u8,
    duration_ms: i32,
    disc_params: *const ble_gap_disc_params,
    cb: ble_gap_event_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gap_disc(own_addr_type, duration_ms, disc_params, cb, cb_arg) }
}
pub unsafe fn ble_gap_disc_active() -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gap_disc_active() }
}
pub unsafe fn ble_gap_disc_cancel() -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gap_disc_cancel() }
}
pub unsafe fn ble_gap_security_initiate(conn_handle: u16) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gap_security_initiate(conn_handle) }
}
pub unsafe fn ble_gap_terminate(conn_handle: u16, hci_reason: u8) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gap_terminate(conn_handle, hci_reason) }
}
pub const BLE_HS_ECONTROLLER: u32 = 12;
pub unsafe fn ble_hs_sched_reset(reason: ::core::ffi::c_int) {
    crate::mock::with(|s| s.resets.push(reason));
}
pub unsafe fn ble_gap_update_params(
    conn_handle: u16,
    params: *const ble_gap_upd_params,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gap_update_params(conn_handle, params) }
}
pub unsafe fn ble_gap_wl_set(addrs: *const ble_addr_t, white_list_count: u8) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gap_wl_set(addrs, white_list_count) }
}
pub unsafe fn ble_gattc_disc_all_chrs(
    conn_handle: u16,
    start_handle: u16,
    end_handle: u16,
    cb: ble_gatt_chr_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe {
        crate::mock::ble_gattc_disc_all_chrs(conn_handle, start_handle, end_handle, cb, cb_arg)
    }
}
pub unsafe fn ble_gattc_disc_all_dscs(
    conn_handle: u16,
    start_handle: u16,
    end_handle: u16,
    cb: ble_gatt_dsc_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe {
        crate::mock::ble_gattc_disc_all_dscs(conn_handle, start_handle, end_handle, cb, cb_arg)
    }
}
pub unsafe fn ble_gattc_disc_all_svcs(
    conn_handle: u16,
    cb: ble_gatt_disc_svc_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gattc_disc_all_svcs(conn_handle, cb, cb_arg) }
}
pub unsafe fn ble_gattc_exchange_mtu(
    conn_handle: u16,
    cb: ble_gatt_mtu_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gattc_exchange_mtu(conn_handle, cb, cb_arg) }
}
pub unsafe fn ble_gattc_read_by_uuid(
    conn_handle: u16,
    start_handle: u16,
    end_handle: u16,
    uuid: *const ble_uuid_t,
    cb: ble_gatt_attr_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe {
        crate::mock::ble_gattc_read_by_uuid(conn_handle, start_handle, end_handle, uuid, cb, cb_arg)
    }
}
pub unsafe fn ble_gattc_read_long(
    conn_handle: u16,
    handle: u16,
    offset: u16,
    cb: ble_gatt_attr_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gattc_read_long(conn_handle, handle, offset, cb, cb_arg) }
}
pub unsafe fn ble_gattc_write_flat(
    conn_handle: u16,
    attr_handle: u16,
    data: *const ::core::ffi::c_void,
    data_len: u16,
    cb: ble_gatt_attr_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe {
        crate::mock::ble_gattc_write_flat(conn_handle, attr_handle, data, data_len, cb, cb_arg)
    }
}
pub unsafe fn ble_gattc_write_long(
    conn_handle: u16,
    attr_handle: u16,
    offset: u16,
    om: *mut os_mbuf,
    cb: ble_gatt_attr_fn,
    cb_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gattc_write_long(conn_handle, attr_handle, offset, om, cb, cb_arg) }
}
pub unsafe fn ble_gattc_write_no_rsp_flat(
    conn_handle: u16,
    attr_handle: u16,
    data: *const ::core::ffi::c_void,
    data_len: u16,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_gattc_write_no_rsp_flat(conn_handle, attr_handle, data, data_len) }
}
pub unsafe fn ble_hs_adv_parse_fields(
    adv_fields: *mut ble_hs_adv_fields,
    src: *const u8,
    src_len: u8,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_hs_adv_parse_fields(adv_fields, src, src_len) }
}
pub unsafe fn ble_hs_lock() {
    unsafe { crate::mock::ble_hs_lock() }
}
pub unsafe fn ble_hs_mbuf_from_flat(buf: *const ::core::ffi::c_void, len: u16) -> *mut os_mbuf {
    unsafe { crate::mock::ble_hs_mbuf_from_flat(buf, len) }
}
pub unsafe fn ble_hs_pvcy_remove_entry(addr_type: u8, addr: *const u8) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_hs_pvcy_remove_entry(addr_type, addr) }
}
pub unsafe fn ble_hs_pvcy_set_resolve_enabled(enable: ::core::ffi::c_int) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_hs_pvcy_set_resolve_enabled(enable) }
}
pub unsafe fn ble_hs_unlock() {
    unsafe { crate::mock::ble_hs_unlock() }
}
pub unsafe fn ble_hs_util_ensure_addr(prefer_random: ::core::ffi::c_int) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_hs_util_ensure_addr(prefer_random) }
}
pub unsafe fn ble_sm_inject_io(conn_handle: u16, pkey: *mut ble_sm_io) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_sm_inject_io(conn_handle, pkey) }
}
pub unsafe fn ble_store_config_delete(
    obj_type: ::core::ffi::c_int,
    key: *const ble_store_key,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_store_config_delete(obj_type, key) }
}
pub unsafe fn ble_store_config_init() {
    unsafe { crate::mock::ble_store_config_init() }
}
pub unsafe fn ble_store_config_read(
    obj_type: ::core::ffi::c_int,
    key: *const ble_store_key,
    value: *mut ble_store_value,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_store_config_read(obj_type, key, value) }
}
pub unsafe fn ble_store_config_write(
    obj_type: ::core::ffi::c_int,
    val: *const ble_store_value,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_store_config_write(obj_type, val) }
}
pub unsafe fn ble_store_util_delete_peer(peer_id_addr: *const ble_addr_t) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_store_util_delete_peer(peer_id_addr) }
}
pub unsafe fn ble_store_write_peer_sec(
    value_sec: *const ble_store_value_sec,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_store_write_peer_sec(value_sec) }
}
pub unsafe fn ble_svc_gap_device_name_set(name: *const ::core::ffi::c_char) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_svc_gap_device_name_set(name) }
}
pub unsafe fn ble_svc_gap_init() {
    unsafe { crate::mock::ble_svc_gap_init() }
}
pub unsafe fn ble_uuid_flat(
    arg1: *const ble_uuid_t,
    arg2: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_uuid_flat(arg1, arg2) }
}
pub unsafe fn ble_uuid_length(arg1: *const ble_uuid_t) -> ::core::ffi::c_int {
    unsafe { crate::mock::ble_uuid_length(arg1) }
}
pub unsafe fn esp_random() -> u32 {
    unsafe { crate::mock::esp_random() }
}
pub unsafe fn nimble_port_freertos_deinit() {
    unsafe { crate::mock::nimble_port_freertos_deinit() }
}
pub unsafe fn nimble_port_freertos_init(host_task_fn: TaskFunction_t) {
    unsafe { crate::mock::nimble_port_freertos_init(host_task_fn) }
}
pub unsafe fn nimble_port_get_dflt_eventq() -> *mut ble_npl_eventq {
    unsafe { crate::mock::nimble_port_get_dflt_eventq() }
}
pub unsafe fn nimble_port_init() -> esp_err_t {
    unsafe { crate::mock::nimble_port_init() }
}
pub unsafe fn nimble_port_run() {
    unsafe { crate::mock::nimble_port_run() }
}
pub unsafe fn npl_freertos_callout_init(
    co: *mut ble_npl_callout,
    evq: *mut ble_npl_eventq,
    ev_cb: ble_npl_event_fn,
    ev_arg: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::npl_freertos_callout_init(co, evq, ev_cb, ev_arg) }
}
pub unsafe fn npl_freertos_callout_is_active(co: *mut ble_npl_callout) -> bool {
    unsafe { crate::mock::npl_freertos_callout_is_active(co) }
}
pub unsafe fn npl_freertos_callout_reset(
    co: *mut ble_npl_callout,
    ticks: ble_npl_time_t,
) -> ble_npl_error_t {
    unsafe { crate::mock::npl_freertos_callout_reset(co, ticks) }
}
pub unsafe fn npl_freertos_callout_stop(co: *mut ble_npl_callout) {
    unsafe { crate::mock::npl_freertos_callout_stop(co) }
}
pub unsafe fn npl_freertos_eventq_put(evq: *mut ble_npl_eventq, ev: *mut ble_npl_event) {
    unsafe { crate::mock::npl_freertos_eventq_put(evq, ev) }
}
pub unsafe fn npl_freertos_funcs_get() -> *mut npl_funcs_t {
    unsafe { crate::mock::npl_freertos_funcs_get() }
}
pub unsafe fn npl_freertos_time_ms_to_ticks(
    ms: u32,
    out_ticks: *mut ble_npl_time_t,
) -> ble_npl_error_t {
    unsafe { crate::mock::npl_freertos_time_ms_to_ticks(ms, out_ticks) }
}
pub unsafe fn os_mbuf_copydata(
    m: *const os_mbuf,
    off: ::core::ffi::c_int,
    len: ::core::ffi::c_int,
    dst: *mut ::core::ffi::c_void,
) -> ::core::ffi::c_int {
    unsafe { crate::mock::os_mbuf_copydata(m, off, len, dst) }
}
pub unsafe fn xQueueGenericCreate(
    uxQueueLength: UBaseType_t,
    uxItemSize: UBaseType_t,
    ucQueueType: u8,
) -> QueueHandle_t {
    unsafe { crate::mock::xQueueGenericCreate(uxQueueLength, uxItemSize, ucQueueType) }
}
pub unsafe fn xQueueGenericSend(
    xQueue: QueueHandle_t,
    pvItemToQueue: *const ::core::ffi::c_void,
    xTicksToWait: TickType_t,
    xCopyPosition: BaseType_t,
) -> BaseType_t {
    unsafe { crate::mock::xQueueGenericSend(xQueue, pvItemToQueue, xTicksToWait, xCopyPosition) }
}
pub unsafe fn xQueuePeek(
    xQueue: QueueHandle_t,
    pvBuffer: *mut ::core::ffi::c_void,
    xTicksToWait: TickType_t,
) -> BaseType_t {
    unsafe { crate::mock::xQueuePeek(xQueue, pvBuffer, xTicksToWait) }
}
pub unsafe fn xQueueReceive(
    xQueue: QueueHandle_t,
    pvBuffer: *mut ::core::ffi::c_void,
    xTicksToWait: TickType_t,
) -> BaseType_t {
    unsafe { crate::mock::xQueueReceive(xQueue, pvBuffer, xTicksToWait) }
}
pub unsafe fn xTaskGetTickCount() -> TickType_t {
    unsafe { crate::mock::xTaskGetTickCount() }
}

pub static mut ble_hs_cfg: ble_hs_cfg = unsafe { core::mem::zeroed() };

pub const BLE_HS_EAPP: u32 = 9;

pub const BLE_HS_EALREADY: u32 = 2;

pub const BLE_HS_EBADDATA: u32 = 10;

pub const BLE_HS_ETIMEOUT: u32 = 13;

pub const BLE_HS_EDONE: u32 = 14;

pub const BLE_HS_ETIMEOUT_HCI: u32 = 19;

pub const BLE_HS_EPREEMPTED: u32 = 29;

pub const BLE_HS_ERR_ATT_BASE: u32 = 256;

pub const BLE_HS_ERR_HCI_BASE: u32 = 512;

pub const BLE_HS_ERR_SM_US_BASE: u32 = 1024;

pub const BLE_HS_ERR_SM_PEER_BASE: u32 = 1280;

pub const BLE_HS_ERR_HW_BASE: u32 = 1536;

pub const BLE_ATT_ERR_READ_NOT_PERMITTED: u32 = 2;

pub const BLE_ATT_ERR_WRITE_NOT_PERMITTED: u32 = 3;

pub const BLE_ATT_ERR_REQ_NOT_SUPPORTED: u32 = 6;

pub const BLE_ATT_ERR_ATTR_NOT_FOUND: u32 = 10;

pub const BLE_ATT_ERR_ATTR_NOT_LONG: u32 = 11;

pub const BLE_ATT_ERR_INVALID_ATTR_VALUE_LEN: u32 = 13;

pub const ble_error_codes_BLE_ERR_UNK_CONN_ID: u32 = 2;

pub const ble_error_codes_BLE_ERR_AUTH_FAIL: u32 = 5;

pub const ble_error_codes_BLE_ERR_PINKEY_MISSING: u32 = 6;

pub const ble_error_codes_BLE_ERR_MEM_CAPACITY: u32 = 7;

pub const ble_error_codes_BLE_ERR_CONN_SPVN_TMO: u32 = 8;

pub const ble_error_codes_BLE_ERR_CONN_LIMIT: u32 = 9;

pub const ble_error_codes_BLE_ERR_CMD_DISALLOWED: u32 = 12;

pub const ble_error_codes_BLE_ERR_CONN_REJ_RESOURCES: u32 = 13;

pub const ble_error_codes_BLE_ERR_REM_USER_CONN_TERM: u32 = 19;

pub const ble_error_codes_BLE_ERR_CONN_PARMS: u32 = 59;

pub const ble_error_codes_BLE_ERR_CONN_TERM_MIC: u32 = 61;

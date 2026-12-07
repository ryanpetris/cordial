#include "platform.h"
#include "esp_random.h"
#include "nimble/nimble_port.h"
#include "nimble/nimble_port_freertos.h"
#include "host/ble_hs.h"
#include "host/ble_gap.h"
#include "host/ble_hs_pvcy.h"
#include "host/ble_esp_gap.h"
#include "host/ble_gatt.h"
#include "host/ble_sm.h"
#include "host/ble_store.h"
#include "services/gap/ble_svc_gap.h"
#include "bonds.h"
#include "host/util/util.h"
#include "store/config/ble_store_config.h"
#include "os/endian.h"
#include "os/os_mbuf.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include <string.h>

void ble_store_config_init(void);
// The pinned NimBLE privacy helper returns the controller's removal status.
int ble_hs_pvcy_remove_entry(uint8_t addr_type,const uint8_t *addr);
// The pinned host handle iterator requires its host lock.
void ble_hs_lock(void);
void ble_hs_unlock(void);
void ble_gap_conn_foreach_handle(ble_gap_conn_foreach_handle_fn *,void *);
// NimBLE's ATT UUID encoder preserves the discovered UUID width.
int ble_uuid_flat(const ble_uuid_t *,void *);
int ble_uuid_length(const ble_uuid_t *);
_Static_assert(MYNEWT_VAL(BLE_GATTS),"HID peers require ATT server replies");

_Static_assert(!MYNEWT_VAL(BLE_STATIC_TO_DYNAMIC),"custom IRK requires static NimBLE privacy state");
_Static_assert(!MYNEWT_VAL(BLE_ENABLE_CONN_REATTEMPT),"Cordial owns connection retries");
enum { SETTLE_IDLE, SETTLE_WAIT_PEER, SETTLE_RETRY, SETTLE_SUBMITTED };
typedef struct {
    uint32_t token;
    uint32_t read_request;
    cordial_ble_peer peer;
    bool started;
    uint16_t connection, interval, create_interval, mtu, read_length;
    uint16_t include_last, include_end;
    uint8_t prompt, error, settling;
    bool pairing, fast, adopted, closing, secure, mtu_done, reported, read_found;
} link;
static link links[MYNEWT_VAL(BLE_MAX_CONNECTIONS)];
static cordial_ble_emit emit;
static QueueHandle_t commands;
static struct ble_npl_event command_event;
static uint64_t scan_id, running_scan;
static bool is_synced, scan_unresolved;
static ble_addr_t reconnect_peers[MYNEWT_VAL(BLE_STORE_MAX_BONDS) - 1];
static bool reconnect_fast[sizeof reconnect_peers / sizeof *reconnect_peers];
static unsigned reconnect_count;
static bool auto_active, auto_cancel, auto_dirty, auto_consumed;
static struct { uint32_t attempt; uint16_t handle; bool fast; } incoming={.handle=BLE_HS_CONN_HANDLE_NONE};
static uint32_t next_attempt, auto_attempt;
static uint16_t auto_interval, auto_retry_interval;
static struct ble_npl_callout incoming_timeout;
static struct ble_npl_callout auto_retry;
static struct ble_npl_callout lengthening_timer;
static struct ble_npl_callout radio_wake, create_timeout;
static ble_npl_time_t lengthening_deadline;
static ble_npl_time_t create_deadline;
static uint32_t auto_retry_deadline;
static unsigned auto_retry_delay_ms, radio_delay_ms;
static bool auto_retry_pending, create_waiting;
static void schedule_radio(void) { ble_npl_eventq_put(nimble_port_get_dflt_eventq(), &command_event); }

static void reject_incoming(void) {
    if(incoming.handle==BLE_HS_CONN_HANDLE_NONE)return;
    int status=ble_gap_terminate(incoming.handle,BLE_ERR_REM_USER_CONN_TERM);
    incoming.attempt=0;
    if(status==BLE_HS_ENOTCONN) {
        incoming.handle=BLE_HS_CONN_HANDLE_NONE;auto_consumed=false;schedule_radio();
    } else {
        // Retry teardown if its completion was lost or the command failed.
        ble_npl_callout_reset(&incoming_timeout,ble_npl_time_ms_to_ticks32(5000));
    }
}
static void incoming_expired(struct ble_npl_event *event) {
    (void)event;
    reject_incoming();
}

// The controller schedules HID radio time at 7.5, 15, and 30 ms, in 1.25 ms units.
enum { INTERVAL_FAST=6, INTERVAL_MEDIUM=12, INTERVAL_SLOW=24, INTERVAL_BUDGET=8 };
typedef struct {
    unsigned live, used;
    bool has_fast_interval, normal_quick;
} interval_load;
static const struct ble_gap_conn_params hid_connection = {
    .scan_itvl=0x0010,.scan_window=0x0010,
    .latency=BLE_GAP_INITIAL_CONN_LATENCY,
    .supervision_timeout=BLE_GAP_INITIAL_SUPERVISION_TIMEOUT,
    .min_ce_len=BLE_GAP_INITIAL_CONN_MIN_CE_LEN,
    .max_ce_len=BLE_GAP_INITIAL_CONN_MAX_CE_LEN,
};
static int gap(struct ble_gap_event *,void *);
static int auto_gap(struct ble_gap_event *,void *);

// Keep on-air scan addresses for fresh pairing. Resolve identities through
// the application-owned identity keys without changing saved records.
static int stop_scan(void) {
    if (ble_gap_disc_active()) {
        int status=ble_gap_disc_cancel();
        if (status) return status;
    }
    if (scan_unresolved) {
        int status=ble_hs_pvcy_set_resolve_enabled(1);
        if (status) return status;
        scan_unresolved=false;
    }
    running_scan=0;
    return 0;
}
// Remove controller privacy before deleting host keys, with no live target link.
static int unpair_view(const ble_addr_t *p) {
    struct ble_gap_conn_desc live;
    if(!ble_gap_conn_find_by_addr(p,&live))return BLE_HS_EBUSY;
    union ble_store_key key={0};union ble_store_value value;key.sec.peer_addr=*p;
    int status=cordial_bonds_read(BLE_STORE_OBJ_TYPE_PEER_SEC,&key,&value);
    if(status && status!=BLE_HS_ENOENT)return status;
    if(cordial_bonds_dirty(p) || (!status && value.sec.irk_present)) {
        // Keep the host keys when the controller cannot remove their privacy entry.
        status=ble_hs_pvcy_remove_entry(p->type,p->val);
        if(status && status!=BLE_HS_HCI_ERR(BLE_ERR_UNK_CONN_ID))return status;
    }
    status=ble_store_util_delete_peer(p);
    if(!status)cordial_bonds_clean(p);
    return status;
}
static int start_scan(void) {
    if (ble_gap_disc_active()) return 0;
    int status=ble_hs_pvcy_set_resolve_enabled(0);
    if(status) return status;
    scan_unresolved=true;
    struct ble_gap_disc_params params={.itvl=0x60,.window=0x30,.filter_duplicates=1};
    status=ble_gap_disc(BLE_OWN_ADDR_PUBLIC,BLE_HS_FOREVER,&params,gap,NULL);
    if(status) (void)stop_scan();
    else running_scan=scan_id;
    return status;
}
static ble_addr_t scan_identity(ble_addr_t raw) {
    ble_addr_t identity=raw, resolved;
    if(raw.type==BLE_ADDR_RANDOM && (raw.val[5]&0xc0)==0x40 &&
       cordial_bonds_resolve_rpa(raw.val,resolved.val,&resolved.type) &&
       resolved.type<=BLE_ADDR_RANDOM && memcmp(resolved.val,BLE_ADDR_ANY->val,6)) identity=resolved;
    return identity;
}

static cordial_ble_peer peer(ble_addr_t address) {
    cordial_ble_peer value = { .random = address.type & 1 };
    for (unsigned i=0;i<6;i++) value.address[i]=address.val[5-i];
    return value;
}
static ble_addr_t address(cordial_ble_peer peer) {
    ble_addr_t value = { .type=peer.random ? BLE_ADDR_RANDOM : BLE_ADDR_PUBLIC };
    for (unsigned i=0;i<6;i++) value.val[i]=peer.address[5-i];
    return value;
}
static link *by_token(uint32_t token) {
    if(!token)return NULL;
    for (unsigned i=0;i<MYNEWT_VAL(BLE_MAX_CONNECTIONS);i++) if (links[i].token==token) return &links[i];
    return NULL;
}
static link *by_handle(uint16_t handle) {
    for (unsigned i=0;i<MYNEWT_VAL(BLE_MAX_CONNECTIONS);i++) if (links[i].token && links[i].connection==handle) return &links[i];
    return NULL;
}

// ATT failures distinguish an unavailable operation from a transport failure.
static uint8_t operation_error(int status) {
    if (!status) return CORDIAL_BLE_OK;
    if (status == BLE_HS_ENOTSUP || status == BLE_HS_ATT_ERR(BLE_ATT_ERR_READ_NOT_PERMITTED)
            || status == BLE_HS_ATT_ERR(BLE_ATT_ERR_WRITE_NOT_PERMITTED)
            || status == BLE_HS_ATT_ERR(BLE_ATT_ERR_REQ_NOT_SUPPORTED)
            || status == BLE_HS_ATT_ERR(BLE_ATT_ERR_ATTR_NOT_LONG)) return CORDIAL_BLE_UNSUPPORTED;
    if (status == BLE_HS_EMSGSIZE || status == BLE_HS_ATT_ERR(BLE_ATT_ERR_INVALID_ATTR_VALUE_LEN)) return CORDIAL_BLE_REPORT_SIZE;
    if (status == BLE_HS_ENOMEM) return CORDIAL_BLE_CAPACITY;
    if (status == BLE_HS_ETIMEOUT) return CORDIAL_BLE_TIMEOUT;
    return CORDIAL_BLE_CONNECTION;
}
static uint8_t bond_error(int status) {
    if(!status)return CORDIAL_BLE_OK;
    if(status==BLE_HS_ENOMEM || status==BLE_HS_HCI_ERR(BLE_ERR_MEM_CAPACITY))return CORDIAL_BLE_CAPACITY;
    if(status==BLE_HS_EBUSY || status==BLE_HS_EALREADY || status==BLE_HS_EPREEMPTED ||
       status==BLE_HS_HCI_ERR(BLE_ERR_CMD_DISALLOWED))return CORDIAL_BLE_BUSY;
    if(status==BLE_HS_ETIMEOUT || status==BLE_HS_ETIMEOUT_HCI ||
       status==BLE_HS_HCI_ERR(BLE_ERR_CONN_SPVN_TMO))return CORDIAL_BLE_TIMEOUT;
    if(status==BLE_HS_ESTORE_FAIL || status==BLE_HS_EBADDATA || status==BLE_HS_ENOENT)return CORDIAL_BLE_STORAGE;
    return CORDIAL_BLE_RADIO;
}
static void bond_complete(const cordial_ble_command *c,int status) {
    cordial_ble_event e={.kind=c->kind==CORDIAL_BLE_FORGET ? CORDIAL_BLE_FORGOTTEN:CORDIAL_BLE_BOND_RESULT,
        .request=c->request,.code=bond_error(status)};emit(&e);
}
static void complete(uint32_t request,int status) {
    cordial_ble_event e={.kind=CORDIAL_BLE_COMPLETE,.request=request,.code=operation_error(status)}; emit(&e);
}
static bool bonds(const ble_addr_t *absent) {
    ble_addr_t addresses[MYNEWT_VAL(BLE_STORE_MAX_BONDS)]; int count=0;
    if (cordial_bonds_peers(addresses,&count,MYNEWT_VAL(BLE_STORE_MAX_BONDS)) || count<0 || count>MYNEWT_VAL(BLE_STORE_MAX_BONDS)) return false;
    cordial_ble_peer peers[MYNEWT_VAL(BLE_STORE_MAX_BONDS)];
    for (int i=0;i<count;i++) {
        // Confirm the forgotten peer is absent before publishing the inventory.
        if(absent && addresses[i].type==absent->type && !memcmp(addresses[i].val,absent->val,6)) return false;
        peers[i]=peer(addresses[i]);
    }
    cordial_ble_event e={.kind=CORDIAL_BLE_BONDS,.data=(const uint8_t *)peers,.length=count*sizeof(peers[0])};emit(&e);return true;
}
// Only failures showing that the peer rejected the stored keys, or wants to
// pair again, report AUTH: authentication failure, a missing key, a MIC
// failure, or a failed pairing exchange. A link that drops or fails while
// encryption starts reports CONNECTION, so reconnects continue.
static uint8_t security_error(int status) {
    if (status==BLE_HS_HCI_ERR(BLE_ERR_AUTH_FAIL) || status==BLE_HS_HCI_ERR(BLE_ERR_PINKEY_MISSING)
        || status==BLE_HS_HCI_ERR(BLE_ERR_CONN_TERM_MIC)
        || (status>=BLE_HS_ERR_SM_US_BASE && status<BLE_HS_ERR_HW_BASE)) return CORDIAL_BLE_AUTH;
    return CORDIAL_BLE_CONNECTION;
}
static void fail(link *l,uint8_t code) {
    if (!l) return;
    if(l->connection!=BLE_HS_CONN_HANDLE_NONE || l->started) {
        // Keep the owner until GAP reports the end of the create or link.
        l->error=code;l->closing=true;
        if(l->connection!=BLE_HS_CONN_HANDLE_NONE)ble_gap_terminate(l->connection,BLE_ERR_REM_USER_CONN_TERM);
        else (void)ble_gap_conn_cancel();
        return;
    }
    cordial_ble_event e={.kind=CORDIAL_BLE_DISCONNECTED,.token=l->token,.code=code};
    emit(&e); memset(l,0,sizeof(*l));
}
// GAP cancellation is asynchronous; auto_cancel tracks the pending completion.
static int cancel_auto(void) {
    if(auto_cancel)return 0;
    int status=ble_gap_conn_cancel();
    // The controller can finish initiation before NimBLE delivers CONNECT.
    if(status && status!=BLE_HS_EALREADY && status!=BLE_HS_HCI_ERR(BLE_ERR_CMD_DISALLOWED))return status;
    auto_cancel=true;
    return 0;
}
static void clear_auto_retry(void) {
    if(auto_retry_pending)ble_npl_callout_stop(&auto_retry);
    auto_retry_pending=false;
    auto_retry_delay_ms=0;
    auto_retry_interval=0;
}
static void wake_radio(struct ble_npl_event *event) {
    (void)event;
    schedule_radio();
}
static void create_timer_expired(struct ble_npl_event *event) {
    if(ble_gap_conn_active()) {
        ble_npl_callout_reset(&create_timeout,ble_npl_time_ms_to_ticks32(1000));
        return;
    }
    wake_radio(event);
}
static void update_radio_wake(bool refused) {
    if(!refused) {
        if(radio_delay_ms)ble_npl_callout_stop(&radio_wake);
        radio_delay_ms=0;
        return;
    }
    if(!radio_delay_ms)radio_delay_ms=250;
    else if(radio_delay_ms<4000)radio_delay_ms*=2;
    ble_npl_callout_reset(&radio_wake,ble_npl_time_ms_to_ticks32(radio_delay_ms));
}
static bool resource_refusal(int status) {
    return status==BLE_HS_HCI_ERR(BLE_ERR_CONN_REJ_RESOURCES) ||
           status==BLE_HS_HCI_ERR(BLE_ERR_CONN_LIMIT) ||
           status==BLE_HS_HCI_ERR(BLE_ERR_MEM_CAPACITY) || status==BLE_HS_ENOMEM;
}
static uint16_t longer_interval(uint16_t interval) {
    return interval==INTERVAL_FAST ? INTERVAL_MEDIUM:INTERVAL_SLOW;
}
static void delay_auto(void) {
    if(!reconnect_count || auto_retry_pending)return;
    if(!auto_retry_delay_ms)auto_retry_delay_ms=250;
    else if(auto_retry_delay_ms<4000)auto_retry_delay_ms*=2;
    ble_npl_time_t ticks=ble_npl_time_ms_to_ticks32(auto_retry_delay_ms);
    auto_retry_deadline=ble_npl_time_get()+ticks;
    // A disconnect or interval change can wake the retry even if the timer fails.
    ble_npl_callout_reset(&auto_retry,ticks);
    auto_retry_pending=true;
}
static bool defer_auto(int status) {
    if(!resource_refusal(status))return false;
    if(reconnect_count && !auto_retry_pending)auto_retry_interval=longer_interval(auto_interval);
    delay_auto();
    return true;
}
static void wake_auto_retry(void) {
    if(!auto_retry_pending)return;
    ble_npl_callout_stop(&auto_retry);
    auto_retry_pending=false;
    schedule_radio();
}
static void retry_budget_changed(void) {
    auto_retry_interval=0;
    wake_auto_retry();
}
static void auto_retry_expired(struct ble_npl_event *event) {
    (void)event;
    // A timer callback already in flight can still enqueue an old expiry.
    if(auto_retry_pending && (int32_t)(ble_npl_time_get()-auto_retry_deadline)>=0)
        wake_auto_retry();
}
static unsigned interval_cost(uint16_t interval) {
    return interval<INTERVAL_MEDIUM ? 4:interval<INTERVAL_SLOW ? 2:1;
}
static void add_interval(interval_load *load,uint16_t interval,bool fast) {
    load->live++;
    load->used+=interval_cost(interval);
    load->has_fast_interval|=interval==INTERVAL_FAST;
    load->normal_quick|=!fast && interval<=INTERVAL_MEDIUM;
}
static bool interval_fits(interval_load load,uint16_t interval) {
    unsigned cap=MYNEWT_VAL(BLE_MAX_CONNECTIONS);
    // Reserve a 30 ms interval for every slot left after this connection.
    return load.live<cap && load.used+interval_cost(interval)+cap-load.live-1<=INTERVAL_BUDGET &&
           (interval!=INTERVAL_FAST || (load.live<=1 && !load.has_fast_interval));
}
static uint16_t entitlement(interval_load load,bool fast) {
    if(fast && interval_fits(load,INTERVAL_FAST))return INTERVAL_FAST;
    if((fast || !load.normal_quick) && interval_fits(load,INTERVAL_MEDIUM))return INTERVAL_MEDIUM;
    return INTERVAL_SLOW;
}
static uint16_t requested_interval(interval_load load,uint16_t current,uint16_t min,uint16_t max) {
    if(current>=min && current<=max)return current;
    uint16_t best=0;
    unsigned distance=UINT16_MAX;
    for(uint16_t interval=INTERVAL_FAST;interval<=INTERVAL_SLOW;interval*=2) {
        unsigned delta=interval<current ? current-interval:interval-current;
        if(interval>=min && interval<=max && delta<distance && interval_fits(load,interval)) {
            best=interval;
            distance=delta;
        }
    }
    return best;
}
typedef struct {
    uint16_t handles[MYNEWT_VAL(BLE_MAX_CONNECTIONS)];
    unsigned count;
} live_connections;
static int collect_handle(uint16_t handle,void *arg) {
    live_connections *live=arg;
    live->handles[live->count++]=handle;
    return live->count==MYNEWT_VAL(BLE_MAX_CONNECTIONS);
}
static link *started_link(void) {
    for(unsigned i=0;i<MYNEWT_VAL(BLE_MAX_CONNECTIONS);i++)
        if(links[i].started && links[i].connection==BLE_HS_CONN_HANDLE_NONE)return &links[i];
    return NULL;
}
static bool reconcile_create(void) {
    if(!is_synced)return false;
    link *direct=started_link();
    bool owner=auto_active || direct, busy=ble_gap_conn_active();
    bool waiting=false, refused=false;
    if(busy && !owner) {
        int status=ble_gap_conn_cancel();
        refused=status && status!=BLE_HS_EALREADY && status!=BLE_HS_HCI_ERR(BLE_ERR_CMD_DISALLOWED);
    }
    live_connections live={0};
    // A central ACL can exist before NimBLE delivers CONNECT.
    ble_hs_lock();
    ble_gap_conn_foreach_handle(collect_handle,&live);
    ble_hs_unlock();
    for(unsigned i=0;i<live.count;i++) {
        uint16_t handle=live.handles[i];
        link *l=by_handle(handle);
        if(handle==incoming.handle || (l && !l->closing))continue;
        if(!l && owner && !busy) {
            waiting=true;
            // Bound feature exchange so a silent peer cannot hold the initiator.
            if(!create_waiting) {
                ble_npl_time_t ticks=ble_npl_time_ms_to_ticks32(5000);
                create_deadline=ble_npl_time_get()+ticks;
                ble_npl_callout_reset(&create_timeout,ticks);
                create_waiting=true;
            }
            if((int32_t)(ble_npl_time_get()-create_deadline)<0) {
                if(!ble_npl_callout_is_active(&create_timeout))
                    ble_npl_callout_reset(&create_timeout,ble_npl_time_ms_to_ticks32(1000));
                continue;
            }
            if(ble_npl_callout_is_active(&create_timeout))ble_npl_callout_stop(&create_timeout);
        }
        int status=ble_gap_terminate(handle,BLE_ERR_REM_USER_CONN_TERM);
        refused|=status && status!=BLE_HS_EALREADY && status!=BLE_HS_ENOTCONN;
    }
    if(!waiting && (create_waiting || (!busy && ble_npl_callout_is_active(&create_timeout)))) {
        ble_npl_callout_stop(&create_timeout);
        create_waiting=false;
    }
    if(busy || waiting)return refused;
    if(direct) {
        direct->started=false;
        if(direct->closing)fail(direct,direct->error);
    }
    if(auto_active) {
        // The reason is unknown, so the retry keeps its interval.
        delay_auto();
        auto_active=auto_cancel=false;
    }
    return refused;
}
static interval_load connection_load(uint16_t exclude) {
    interval_load load={0};
    live_connections live={0};
    // Central ACLs occupy radio time during feature and version exchange, before CONNECT.
    ble_hs_lock();
    ble_gap_conn_foreach_handle(collect_handle,&live);
    ble_hs_unlock();
    for(unsigned i=0;i<live.count;i++) {
        uint16_t handle=live.handles[i];
        struct ble_gap_conn_desc desc;
        if(handle==exclude || ble_gap_conn_find(handle,&desc))continue;
        const link *l=by_handle(handle);
        add_interval(&load,desc.conn_itvl,l ? l->fast:handle==incoming.handle && incoming.fast);
    }
    return load;
}
static bool fast_reconnect_peer(const ble_addr_t *peer) {
    for(unsigned i=0;i<reconnect_count;i++)
        if((peer->type & 1)==reconnect_peers[i].type && !memcmp(peer->val,reconnect_peers[i].val,6))
            return reconnect_fast[i];
    return false;
}
static struct ble_gap_conn_params connection_params(uint16_t interval) {
    struct ble_gap_conn_params params=hid_connection;
    params.itvl_min=params.itvl_max=interval;
    return params;
}
static bool retry_direct(link *l,int status) {
    if(l->closing || !resource_refusal(status) || l->create_interval==INTERVAL_SLOW)return false;
    l->create_interval=longer_interval(l->create_interval);
    l->started=false;
    return true;
}
static void finish_lengthening(link *l) {
    if(!l->settling)return;
    l->settling=SETTLE_IDLE;
    ble_npl_callout_stop(&lengthening_timer);
}
static bool lengthening_due(void) {
    return (int32_t)(ble_npl_time_get()-lengthening_deadline)>=0;
}
static void lengthening_expired(struct ble_npl_event *event) {
    (void)event;
    if(!lengthening_due())return;
    for(unsigned i=0;i<MYNEWT_VAL(BLE_MAX_CONNECTIONS);i++) {
        link *l=&links[i];
        if(!l->settling)continue;
        finish_lengthening(l);
        schedule_radio();
        return;
    }
}
static void settle_interval(link *l,const struct ble_gap_conn_desc *desc) {
    interval_load load=connection_load(l->connection);
    uint16_t interval=entitlement(load,l->fast);
    if(l->closing || load.live || l->create_interval>=interval || desc->conn_itvl>=interval) {
        finish_lengthening(l);
        return;
    }
    const struct ble_gap_upd_params params={
        .itvl_min=interval,.itvl_max=interval,.latency=desc->conn_latency,
        .supervision_timeout=desc->supervision_timeout,
        .min_ce_len=BLE_GAP_INITIAL_CONN_MIN_CE_LEN,.max_ce_len=BLE_GAP_INITIAL_CONN_MAX_CE_LEN,
    };
    int status=ble_gap_update_params(l->connection,&params);
    if(status && status!=BLE_HS_EALREADY) {
        finish_lengthening(l);
        return;
    }
    if(!l->settling) {
        ble_npl_time_t ticks=ble_npl_time_ms_to_ticks32(2000);
        lengthening_deadline=ble_npl_time_get()+ticks;
        if(ble_npl_callout_reset(&lengthening_timer,ticks))
            return;
    }
    l->settling=status==BLE_HS_EALREADY ? SETTLE_WAIT_PEER:SETTLE_SUBMITTED;
}
static void interval_updated(uint16_t handle,int status) {
    link *l=by_handle(handle);
    if(!l)return;
    if(l->settling==SETTLE_SUBMITTED) {
        finish_lengthening(l);
        schedule_radio();
    } else if(l->settling==SETTLE_WAIT_PEER) {
        // A disconnect can also complete the update. Retry after GAP retires that link.
        l->settling=SETTLE_RETRY;
        schedule_radio();
    }
    if(status)return;
    struct ble_gap_conn_desc desc;
    if(ble_gap_conn_find(handle,&desc))return;
    uint16_t old=l->interval;
    l->interval=desc.conn_itvl;
    if(old && l->interval>old)retry_budget_changed();
}

static bool resume_radio(void) {
    if(!is_synced)return false;
    if((!scan_id || running_scan!=scan_id) && (ble_gap_disc_active() || scan_unresolved) && stop_scan())return true;
    link *pending=started_link(),*lengthening=NULL;
    unsigned normal=0;
    bool pairing=false;
    for(unsigned i=0;i<MYNEWT_VAL(BLE_MAX_CONNECTIONS);i++) if(links[i].token) {
        normal+=!links[i].pairing;
        pairing|=links[i].pairing;
        if(links[i].settling)lengthening=&links[i];
        if(!pending && links[i].connection==BLE_HS_CONN_HANDLE_NONE) pending=&links[i];
    }
    if(lengthening && lengthening->settling==SETTLE_RETRY && !lengthening_due()) {
        struct ble_gap_conn_desc desc;
        if(!ble_gap_conn_find(lengthening->connection,&desc))settle_interval(lengthening,&desc);
        else finish_lengthening(lengthening);
        if(!lengthening->settling)lengthening=NULL;
    }
    if(auto_active) {
        if(pending || scan_id || auto_dirty || !reconnect_count)return cancel_auto()!=0;
        return false;
    }
    if(ble_gap_conn_active() || incoming.handle!=BLE_HS_CONN_HANDLE_NONE)return false;
    if(pending) {
        if(pending->started || lengthening)return false;
        if(stop_scan())return true;
        ble_addr_t p=address(pending->peer);
        interval_load load=connection_load(BLE_HS_CONN_HANDLE_NONE);
        uint16_t desired=entitlement(load,pending->fast);
        bool fallback=pending->create_interval>desired;
        pending->create_interval=fallback ? pending->create_interval:desired;
        struct ble_gap_conn_params params=connection_params(pending->create_interval);
        int status=ble_gap_connect(BLE_OWN_ADDR_PUBLIC,&p,30000,&params,gap,(void *)(uintptr_t)pending->token);
        if(status) {
            if(!retry_direct(pending,status))fail(pending,CORDIAL_BLE_CONNECTION);
            schedule_radio();
        }
        else pending->started=true;
        return false;
    }
    if(scan_id)return start_scan()!=0;
    if(!reconnect_count || auto_consumed || normal+pairing>=MYNEWT_VAL(BLE_MAX_CONNECTIONS))return false;
    if(auto_retry_pending)return false;
    // Finish the sole-link update before initiating a second link.
    if(lengthening)return false;
    interval_load load=connection_load(BLE_HS_CONN_HANDLE_NONE);
    // A fast peer's entitlement is never slower than a normal peer's.
    bool fast=false;
    for(unsigned i=0;i<reconnect_count;i++)fast|=reconnect_fast[i];
    uint16_t desired=entitlement(load,fast);
    bool fallback=auto_retry_interval>desired;
    auto_interval=fallback ? auto_retry_interval:desired;
    int status=ble_gap_wl_set(reconnect_peers,reconnect_count);
    if(!status) {
        auto_dirty=false;
        if(!++auto_attempt)++auto_attempt;
        struct ble_gap_conn_params params=connection_params(auto_interval);
        status=ble_gap_connect(BLE_OWN_ADDR_PUBLIC,NULL,BLE_HS_FOREVER,&params,auto_gap,(void *)(uintptr_t)auto_attempt);
    }
    if(!status)auto_active=true;
    else if(!defer_auto(status))delay_auto();
    return false;
}
static void security_ready(link *l) {
    if (!l || l->closing || !l->secure || !l->mtu_done) return;
    struct ble_gap_conn_desc desc;
    if (ble_gap_conn_find(l->connection,&desc)) { fail(l,CORDIAL_BLE_CONNECTION);return; }
    if (!bonds(NULL)) { fail(l,CORDIAL_BLE_STORAGE);return; }
    if (!l->reported) {
        cordial_ble_event connected={.kind=CORDIAL_BLE_CONNECTED,.token=l->token,.number=l->mtu-3};emit(&connected);
    }
    cordial_ble_event e={.kind=CORDIAL_BLE_SECURITY,.token=l->token,.peer=peer(desc.peer_id_addr),
        .bonded=desc.sec_state.bonded,.encrypted=desc.sec_state.encrypted,
        .authenticated=1+desc.sec_state.authenticated,.key_size=desc.sec_state.key_size};
    // NimBLE exposes SC on the bond, not ble_gap_sec_state. This central uses
    // the peer LTK; only report its metadata after matching the encrypted link.
    struct ble_store_key_sec key={.peer_addr=desc.peer_id_addr};
    struct ble_store_value_sec value;
    if (desc.sec_state.encrypted && desc.sec_state.bonded &&
        !ble_store_read_peer_sec(&key,&value) && value.ltk_present &&
        value.key_size==desc.sec_state.key_size && value.authenticated==desc.sec_state.authenticated)
        e.secure_connections=1+value.sc;
    l->reported=true;emit(&e);
}
static int mtu_callback(uint16_t conn,const struct ble_gatt_error *error,uint16_t mtu,void *arg) {
    (void)conn;link *l=by_token((uint32_t)(uintptr_t)arg);
    if (!l) return 0;
    l->mtu=error->status ? 23:mtu;l->mtu_done=true;security_ready(l);return 0;
}
static void connected(link *l) {
    if (l->closing) { ble_gap_terminate(l->connection,BLE_ERR_REM_USER_CONN_TERM);return; }
    if (ble_gattc_exchange_mtu(l->connection,mtu_callback,(void *)(uintptr_t)l->token)) { l->mtu=23;l->mtu_done=true; }
    struct ble_gap_conn_desc desc;
    if(!ble_gap_conn_find(l->connection,&desc)) {
        l->interval=desc.conn_itvl;
        settle_interval(l,&desc);
        if(desc.sec_state.encrypted && desc.sec_state.bonded) {
            l->secure=true;security_ready(l);return;
        }
    }
    int status=ble_gap_security_initiate(l->connection);
    if(status && status!=BLE_HS_EALREADY)fail(l,security_error(status));
}
static int timing_request(struct ble_gap_event *event,const link *direct) {
    uint16_t handle=event->conn_update_req.conn_handle;
    const link *l=direct ? direct:by_handle(handle);
    const struct ble_gap_upd_params *peer=event->conn_update_req.peer_params;
    struct ble_gap_conn_desc desc;
    bool known=!ble_gap_conn_find(handle,&desc);
    uint16_t current=known ? desc.conn_itvl:0;
    interval_load load=connection_load(handle);
    bool settling=l && l->settling;
    uint16_t chosen=known && !settling ?
        requested_interval(load,current,peer->itvl_min,peer->itvl_max):0;
    int status=chosen ? 0:BLE_ERR_CONN_PARMS;
    if(chosen) {
        struct ble_gap_upd_params *params=event->conn_update_req.self_params;
        // NimBLE uses the mutable request storage directly for L2CAP.
        if(!params)params=(struct ble_gap_upd_params *)peer;
        params->itvl_min=params->itvl_max=chosen;
    }
    return status;
}
static int auto_gap(struct ble_gap_event *event,void *arg) {
    uint32_t attempt=(uint32_t)(uintptr_t)arg;
    if(event->type==BLE_GAP_EVENT_CONNECT && (attempt!=auto_attempt || !auto_active)) {
        if(!event->connect.status)ble_gap_terminate(event->connect.conn_handle,BLE_ERR_REM_USER_CONN_TERM);
        schedule_radio();
        return 0;
    }
    // The ACL can disconnect during remote-version exchange, before NimBLE
    // reports CONNECT. Older accepted auto links retain their own callback ID.
    if(event->type==BLE_GAP_EVENT_DISCONNECT && attempt==auto_attempt && auto_active) {
        uint16_t handle=event->disconnect.conn.conn_handle;
        if(handle!=incoming.handle && !by_handle(handle)) {
            auto_active=auto_cancel=false;
            delay_auto();
        }
    }
    return gap(event,NULL);
}
static int gap(struct ble_gap_event *event,void *arg) {
    link *l=by_token((uint32_t)(uintptr_t)arg);
    switch (event->type) {
    case BLE_GAP_EVENT_DISC: {
        struct ble_hs_adv_fields fields;
        if (!scan_id || running_scan!=scan_id || !scan_unresolved || event->disc.addr.type>BLE_ADDR_RANDOM ||
            ble_hs_adv_parse_fields(&fields,event->disc.data,event->disc.length_data)) return 0;
        cordial_ble_event e={.kind=CORDIAL_BLE_FOUND,.scan=scan_id,.peer=peer(scan_identity(event->disc.addr)),.address=peer(event->disc.addr),.rssi=event->disc.rssi,
            .code=event->disc.event_type==BLE_HCI_ADV_RPT_EVTYPE_ADV_IND || event->disc.event_type==BLE_HCI_ADV_RPT_EVTYPE_DIR_IND,
            .number=fields.appearance_is_present ? fields.appearance:0,
            .data=fields.name,.length=fields.name_len};emit(&e);return 0;
    }
    case BLE_GAP_EVENT_DISC_COMPLETE:
        schedule_radio();return 0;
    case BLE_GAP_EVENT_CONNECT:
        if(!arg) {
            bool expected=auto_active;
            auto_active=auto_cancel=false;
            if(!event->connect.status) {
                clear_auto_retry();
                struct ble_gap_conn_desc desc;
                if(!expected || incoming.attempt ||
                   ble_gap_conn_find(event->connect.conn_handle,&desc)) {
                    ble_gap_terminate(event->connect.conn_handle,BLE_ERR_REM_USER_CONN_TERM);
                } else {
                    if(!++next_attempt)++next_attempt;
                    incoming.attempt=next_attempt;incoming.handle=event->connect.conn_handle;
                    incoming.fast=fast_reconnect_peer(&desc.peer_id_addr);
                    auto_consumed=true;
                    ble_npl_callout_reset(&incoming_timeout,ble_npl_time_ms_to_ticks32(5000));
                    cordial_ble_event e={.kind=CORDIAL_BLE_INCOMING,.number=incoming.attempt,.peer=peer(desc.peer_id_addr)};emit(&e);
                }
            } else if(!defer_auto(event->connect.status) && event->connect.status!=BLE_HS_EAPP &&
                      event->connect.status!=BLE_HS_EPREEMPTED)delay_auto();
            // A completed initiation failure releases NimBLE's master state.
            // Keep waiting for eligible peers; host resets have reset_cb.
            schedule_radio();return 0;
        }
        if (!l) { if(!event->connect.status) ble_gap_terminate(event->connect.conn_handle,BLE_ERR_REM_USER_CONN_TERM);schedule_radio();return 0; }
        l->started=false;
        if (event->connect.status) {
            if(l->closing)fail(l,l->error);
            else if(event->connect.status!=BLE_HS_EPREEMPTED && !retry_direct(l,event->connect.status))
                fail(l,CORDIAL_BLE_CONNECTION);
            schedule_radio();return 0;
        }
        l->connection=event->connect.conn_handle;
        connected(l);schedule_radio();return 0;
    case BLE_GAP_EVENT_DISCONNECT: {
        schedule_radio();
        if(l && l->started && l->connection==BLE_HS_CONN_HANDLE_NONE) {
            l->started=false;
            if(l->closing)fail(l,l->error);
            return 0;
        }
        if(incoming.handle==event->disconnect.conn.conn_handle) {
            incoming.attempt=0;incoming.handle=BLE_HS_CONN_HANDLE_NONE;auto_consumed=false;ble_npl_callout_stop(&incoming_timeout);
            retry_budget_changed();
        }
        l=by_handle(event->disconnect.conn.conn_handle);if (!l) return 0;
        finish_lengthening(l);
        retry_budget_changed();
        cordial_ble_event e={.kind=CORDIAL_BLE_DISCONNECTED,.token=l->token,
            .code=l->error ? l->error:(l->closing ? CORDIAL_BLE_OK:CORDIAL_BLE_CONNECTION)};
        // A peer that rejects the stored keys can drop the link while
        // encryption starts, before or instead of an encryption event.
        if(!l->reported && e.code==CORDIAL_BLE_CONNECTION && security_error(event->disconnect.reason)==CORDIAL_BLE_AUTH)
            e.code=CORDIAL_BLE_AUTH;
        if(!bonds(NULL)) e.code=CORDIAL_BLE_STORAGE;
        emit(&e);memset(l,0,sizeof(*l));return 0;
    }
    case BLE_GAP_EVENT_CONN_UPDATE:
        interval_updated(event->conn_update.conn_handle,event->conn_update.status);return 0;
    case BLE_GAP_EVENT_ENC_CHANGE: {
        l=by_handle(event->enc_change.conn_handle);if (!l || l->closing) return 0;
        struct ble_gap_conn_desc desc;
        if (event->enc_change.status) { fail(l,security_error(event->enc_change.status));return 0; }
        if (ble_gap_conn_find(l->connection,&desc)) { fail(l,CORDIAL_BLE_CONNECTION);return 0; }
        if (!desc.sec_state.encrypted || !desc.sec_state.bonded) { fail(l,CORDIAL_BLE_AUTH);return 0; }
        l->secure=true;security_ready(l);return 0;
    }
    case BLE_GAP_EVENT_PASSKEY_ACTION: {
        l=by_handle(event->passkey.conn_handle);if (!l || !l->pairing || l->adopted || l->closing) { if(l) fail(l,CORDIAL_BLE_AUTH);return 0; }
        cordial_ble_event e={.kind=CORDIAL_BLE_PROMPT,.token=l->token};
        l->prompt=event->passkey.params.action;
        if (l->prompt==BLE_SM_IOACT_DISP) {
            struct ble_sm_io io={.action=BLE_SM_IOACT_DISP,.passkey=esp_random()%1000000};
            int status=ble_sm_inject_io(l->connection,&io);
            if (status) { fail(l,CORDIAL_BLE_AUTH);return 0; }
            e.code=CORDIAL_BLE_DISPLAY;e.number=io.passkey;
        } else if (l->prompt==BLE_SM_IOACT_INPUT) e.code=CORDIAL_BLE_ENTER;
        else if (l->prompt==BLE_SM_IOACT_NUMCMP) { e.code=CORDIAL_BLE_CONFIRM;e.number=event->passkey.params.numcmp; }
        else { fail(l,CORDIAL_BLE_AUTH);return 0; }
        emit(&e);return 0;
    }
    case BLE_GAP_EVENT_REPEAT_PAIRING: {
        l=by_handle(event->repeat_pairing.conn_handle);
        // A saved device that asks to pair again has lost its bond.
        if(l && (!l->pairing || l->adopted) && !l->closing) { fail(l,CORDIAL_BLE_AUTH);return BLE_GAP_REPEAT_PAIRING_IGNORE; }
        if(!l || !l->pairing || l->adopted || l->closing)return BLE_GAP_REPEAT_PAIRING_IGNORE;
        struct ble_gap_conn_desc desc;
        if(ble_gap_conn_find(l->connection,&desc))return BLE_GAP_REPEAT_PAIRING_IGNORE;
        struct ble_store_key_sec key={.peer_addr=desc.peer_id_addr};
        struct ble_store_value_sec value;
        if(!ble_store_read_peer_sec(&key,&value) && value.irk_present && cordial_bonds_mark_dirty(&desc.peer_id_addr))return BLE_GAP_REPEAT_PAIRING_IGNORE;
        if(ble_store_util_delete_peer(&desc.peer_id_addr))return BLE_GAP_REPEAT_PAIRING_IGNORE;
        return BLE_GAP_REPEAT_PAIRING_RETRY;
    }
    case BLE_GAP_EVENT_NOTIFY_RX: {
        l=by_handle(event->notify_rx.conn_handle);if (!l || !l->secure || l->closing) return 0;
        uint8_t data[512];uint16_t length=OS_MBUF_PKTLEN(event->notify_rx.om);
        if (length>sizeof(data) || os_mbuf_copydata(event->notify_rx.om,0,length,data)) { fail(l,CORDIAL_BLE_OVERFLOW);return 0; }
        cordial_ble_event e={.kind=CORDIAL_BLE_NOTIFICATION,.token=l->token,.handle=event->notify_rx.attr_handle,.data=data,.length=length};emit(&e);return 0;
    }
    case BLE_GAP_EVENT_CONN_UPDATE_REQ:
    case BLE_GAP_EVENT_L2CAP_UPDATE_REQ:
        return timing_request(event,l);
    default:return 0;
    }
}

static int emit_uuid(cordial_ble_event *e,const ble_uuid_t *uuid) {
    uint8_t data[16];
    int status=ble_uuid_flat(uuid,data);
    if(status) { complete(e->request,status);return status; }
    e->data=data;
    e->length=ble_uuid_length(uuid);
    emit(e);
    return 0;
}
static int service_callback(uint16_t conn,const struct ble_gatt_error *error,const struct ble_gatt_svc *service,void *arg) {
    (void)conn;uint32_t request=(uint32_t)(uintptr_t)arg;
    if (error->status) { complete(request,error->status==BLE_HS_EDONE ? 0:error->status);return 0; }
    cordial_ble_event e={.kind=CORDIAL_BLE_SERVICE,.request=request,.start=service->start_handle,.end=service->end_handle};
    return emit_uuid(&e,&service->uuid.u);
}
static int characteristic_callback(uint16_t conn,const struct ble_gatt_error *error,const struct ble_gatt_chr *c,void *arg) {
    (void)conn;uint32_t request=(uint32_t)(uintptr_t)arg;
    if (error->status) { complete(request,error->status==BLE_HS_EDONE ? 0:error->status);return 0; }
    cordial_ble_event e={.kind=CORDIAL_BLE_CHARACTERISTIC,.request=request,.start=c->def_handle,.handle=c->val_handle,.properties=c->properties};
    return emit_uuid(&e,&c->uuid.u);
}
static int descriptor_callback(uint16_t conn,const struct ble_gatt_error *error,uint16_t characteristic,const struct ble_gatt_dsc *d,void *arg) {
    (void)conn;(void)characteristic;uint32_t request=(uint32_t)(uintptr_t)arg;
    if (error->status) { complete(request,error->status==BLE_HS_EDONE ? 0:error->status);return 0; }
    cordial_ble_event e={.kind=CORDIAL_BLE_DESCRIPTOR,.request=request,.handle=d->handle};
    return emit_uuid(&e,&d->uuid.u);
}
static int include_callback(uint16_t conn,const struct ble_gatt_error *error,struct ble_gatt_attr *attr,void *arg);
static int read_includes(uint16_t conn,uint16_t start,uint16_t end,void *arg) {
    // Read By Type returns the declaration handle with each value.
    return ble_gattc_read_by_uuid(conn,start,end,BLE_UUID16_DECLARE(0x2802),include_callback,arg);
}
static int include_callback(uint16_t conn,const struct ble_gatt_error *error,struct ble_gatt_attr *attr,void *arg) {
    uint32_t request=(uint32_t)(uintptr_t)arg;
    link *l=by_handle(conn);
    if (!l || l->read_request!=request) return 0;

    int status=error->status;
    if (status==BLE_HS_EDONE) {
        // Each response covers only one page. Even a skipped value advances the range.
        status=0;
        if (l->read_found && l->include_last<l->include_end) {
            l->read_found=false;
            status=read_includes(conn,l->include_last+1,l->include_end,arg);
            if (!status) return 0;
        }
    } else if (status>BLE_HS_ERR_ATT_BASE && status<BLE_HS_ERR_HCI_BASE) {
        status=0;
    } else if (!status) {
        if (attr->handle<=l->include_last || attr->handle>l->include_end) {
            status=BLE_HS_EBADDATA;
        } else {
            l->include_last=attr->handle;
            l->read_found=true;
            uint16_t length=OS_MBUF_PKTLEN(attr->om);
            if (length!=4 && length!=6) return 0;
            uint8_t data[6];
            if (!os_mbuf_copydata(attr->om,0,length,data)) {
                cordial_ble_event e={.kind=CORDIAL_BLE_INCLUDE,.request=request,.handle=attr->handle,
                    .start=get_le16(data),.end=get_le16(data+2),.data=data+4,.length=length-4};
                emit(&e);
                return 0;
            }
            status=BLE_HS_EMSGSIZE;
        }
    }
    l->read_request=0;
    complete(request,status);
    return status;
}
static int read_callback(uint16_t conn,const struct ble_gatt_error *error,struct ble_gatt_attr *attr,void *arg) {
    uint32_t request=(uint32_t)(uintptr_t)arg;
    link *l=by_handle(conn);
    if (!l || l->read_request!=request) return 0;
    if (error->status) {
        int status=error->status;
        // A fixed-length value can reject the trailing Read Blob after a full
        // Read response. The owner checks the report's declared length.
        if (status==BLE_HS_EDONE || (status==BLE_HS_ATT_ERR(BLE_ATT_ERR_ATTR_NOT_LONG) && l->read_length)) status=0;
        l->read_request=0;complete(request,status);return 0;
    }
    uint8_t data[512];uint16_t length=OS_MBUF_PKTLEN(attr->om);
    if (length>sizeof(data) || os_mbuf_copydata(attr->om,0,length,data)) { l->read_request=0;complete(request,BLE_HS_EMSGSIZE);return BLE_HS_EMSGSIZE; }
    // Report Map reads can be longer than individual HID reports. Owners
    // validate the assembled descriptor, report, or information value.
    if (attr->offset!=l->read_length || length>2048-l->read_length) {
        l->read_request=0;complete(request,BLE_HS_EMSGSIZE);return BLE_HS_EMSGSIZE;
    }
    l->read_length+=length;
    cordial_ble_event e={.kind=CORDIAL_BLE_DATA,.request=request,.offset=attr->offset,.length=length,.data=data};emit(&e);return 0;
}
// Read Using Characteristic UUID delivers only the first matching attribute.
// Any ATT error response from the peer, such as Attribute Not Found, means it
// offers no readable value and completes as UNSUPPORTED. Host and transport
// failures never do, so the owner can tell the two apart.
static void complete_uuid(uint32_t request,int status) {
    uint8_t code=operation_error(status);
    if(status>BLE_HS_ERR_ATT_BASE && status<BLE_HS_ERR_HCI_BASE) code=CORDIAL_BLE_UNSUPPORTED;
    else if(code==CORDIAL_BLE_UNSUPPORTED) code=CORDIAL_BLE_CONNECTION;
    cordial_ble_event e={.kind=CORDIAL_BLE_COMPLETE,.request=request,.code=code}; emit(&e);
}
static int uuid_callback(uint16_t conn,const struct ble_gatt_error *error,struct ble_gatt_attr *attr,void *arg) {
    uint32_t request=(uint32_t)(uintptr_t)arg;
    link *l=by_handle(conn);
    if (!l || l->read_request!=request) return 0;
    if (error->status) { l->read_request=0;complete_uuid(request,error->status==BLE_HS_EDONE ? 0:error->status);return 0; }
    if (l->read_found) return 0;
    uint8_t data[512];uint16_t length=OS_MBUF_PKTLEN(attr->om);
    if (length>sizeof(data) || os_mbuf_copydata(attr->om,0,length,data)) { l->read_request=0;complete_uuid(request,BLE_HS_EMSGSIZE);return BLE_HS_EMSGSIZE; }
    l->read_found=true;
    cordial_ble_event e={.kind=CORDIAL_BLE_DATA,.request=request,.offset=0,.length=length,.data=data};emit(&e);return 0;
}
static int write_callback(uint16_t conn,const struct ble_gatt_error *error,struct ble_gatt_attr *attr,void *arg) {
    (void)conn;(void)attr;complete((uint32_t)(uintptr_t)arg,error->status);return 0;
}
static void command(const cordial_ble_command *c) {
    link *l=by_token(c->token);int status=0;
    if(!is_synced && c->kind!=CORDIAL_BLE_FORGET) {
        if(c->kind==CORDIAL_BLE_CONNECT) {
            cordial_ble_event e={.kind=CORDIAL_BLE_DISCONNECTED,.token=c->token,.code=CORDIAL_BLE_RADIO};emit(&e);
        } else if(c->kind==CORDIAL_BLE_IMPORT || c->kind==CORDIAL_BLE_EXPORT) {
            bond_complete(c,BLE_HS_ENOTSYNCED);
        } else if(c->request) complete(c->request,BLE_HS_ENOTSYNCED);
        return;
    }
    if(c->kind==CORDIAL_BLE_RECONNECT) {
        if(c->length/sizeof(cordial_ble_target)>sizeof reconnect_peers/sizeof *reconnect_peers || c->length%sizeof(cordial_ble_target))return;
        reconnect_count=c->length/sizeof(cordial_ble_target);
        auto_retry_interval=0;
        if(!reconnect_count)clear_auto_retry();
        for(unsigned i=0;i<reconnect_count;i++) {
            cordial_ble_target p;memcpy(&p,c->data+i*sizeof(p),sizeof(p));
            reconnect_peers[i]=address(p.peer);reconnect_fast[i]=p.fast;
        }
        auto_dirty=true;auto_consumed=false;return;
    }
    if(c->kind==CORDIAL_BLE_ACCEPT) {
        bool valid=incoming.attempt && incoming.attempt==c->number;
        if(!valid) {
            if(c->token) { cordial_ble_event e={.kind=CORDIAL_BLE_DISCONNECTED,.token=c->token,.code=CORDIAL_BLE_CONNECTION};emit(&e); }
            return;
        }
        uint16_t handle=incoming.handle;
        incoming.attempt=0;ble_npl_callout_stop(&incoming_timeout);
        if(!c->token) { reject_incoming();return; }
        for(unsigned i=0;i<MYNEWT_VAL(BLE_MAX_CONNECTIONS);i++)
            if(!links[i].token && !l) l=&links[i];
        if(!l) {
            reject_incoming();
            cordial_ble_event e={.kind=CORDIAL_BLE_DISCONNECTED,.token=c->token,.code=CORDIAL_BLE_CAPACITY};emit(&e);return;
        }
        incoming.handle=BLE_HS_CONN_HANDLE_NONE;
        *l=(link){.token=c->token,.connection=handle,.create_interval=auto_interval,.fast=incoming.fast,.mtu=23};
        connected(l);return;
    }
    if (c->kind==CORDIAL_BLE_SCAN) {
        scan_id=c->enabled ? c->scan:0;
        return;
    }
    if(c->kind==CORDIAL_BLE_IMPORT || c->kind==CORDIAL_BLE_EXPORT) {
        uint8_t data[145];ble_addr_t p=address(c->peer);
        bool change=c->kind==CORDIAL_BLE_IMPORT && !cordial_bonds_same_privacy(c->data,c->length);
        bool imported=false;
        if(c->kind==CORDIAL_BLE_IMPORT) {
            if(c->length!=145 || c->data[8]!=2 || c->data[9]>1)status=BLE_HS_EBADDATA;
            else {
                p.type=c->data[9];for(unsigned i=0;i<6;i++)p.val[i]=c->data[15-i];
                change=change || cordial_bonds_dirty(&p);
                struct ble_gap_conn_desc live;
                if(change && !ble_gap_conn_find_by_addr(&p,&live)) {
                    // The established link keeps its negotiated session keys.
                    // Update the authoritative host view now; defer controller
                    // privacy replacement until Disconnected -> sync.
                    status=cordial_bonds_mark_dirty(&p);
                    change=false;
                }
                if(change) {
                    status=stop_scan();
                    if(!status) {status=unpair_view(&p);}
                }
                if(!status) {
                    status=cordial_bonds_import(c->data,c->length);
                    imported=!status;
                }
                if(!status && change) {
                    union ble_store_key key={0};union ble_store_value value;key.sec.peer_addr=p;
                    int read=cordial_bonds_read(BLE_STORE_OBJ_TYPE_PEER_SEC,&key,&value);
                    if(!read) {
                        if(value.sec.irk_present)status=cordial_bonds_mark_dirty(&p);
                        if(!status)status=ble_store_write_peer_sec(&value.sec);
                        if(!status)cordial_bonds_clean(&p);
                    }
                    else if(read!=BLE_HS_ENOENT)status=read;
                }
            }
        } else status=cordial_bonds_export(&p,data);
        // A failed resolving-list update must not look installed on the next import.
        if(status && change && imported) (void)unpair_view(&p);
        if(!status && !bonds(NULL))status=BLE_HS_ESTORE_FAIL;
        cordial_ble_event e={.kind=CORDIAL_BLE_BOND_RESULT,.request=c->request,.code=bond_error(status),
            .data=data,.length=(!status && c->kind==CORDIAL_BLE_EXPORT)?145:0};emit(&e);return;
    }
    if (c->kind==CORDIAL_BLE_FORGET) {
        ble_addr_t p=address(c->peer);
        status=stop_scan();
        if(!status) { status=unpair_view(&p); }
        if(!status && !bonds(&p))status=BLE_HS_ESTORE_FAIL;
        bond_complete(c,status);
        return;
    }
    if (c->kind==CORDIAL_BLE_CONNECT) {
        bool pairing=false;
        for(unsigned i=0;i<MYNEWT_VAL(BLE_MAX_CONNECTIONS);i++) {
            if(links[i].token) pairing|=links[i].pairing;
            else if(!l) l=&links[i];
        }
        if (!l || (c->pairing && pairing)) { cordial_ble_event e={.kind=CORDIAL_BLE_DISCONNECTED,.token=c->token,.code=CORDIAL_BLE_CAPACITY};emit(&e);return; }
        *l=(link){.token=c->token,.connection=BLE_HS_CONN_HANDLE_NONE,.pairing=c->pairing,.fast=c->fast,.mtu=23};
        l->peer=c->peer;
        return;
    }
    if (c->kind==CORDIAL_BLE_PROMOTE) { if(l) l->pairing=false;return; }
    if (!l || l->closing) { if(c->request) complete(c->request,BLE_HS_ENOTCONN);return; }
    if (c->kind==CORDIAL_BLE_ADOPT) { l->adopted=true;return; }
    if (c->kind==CORDIAL_BLE_DISCONNECT) {
        fail(l,CORDIAL_BLE_OK);
        return;
    }
    if (c->kind==CORDIAL_BLE_REPLY) {
        if (!c->accept || !l->pairing || l->adopted) { fail(l,CORDIAL_BLE_AUTH);return; }
        struct ble_sm_io io={.action=l->prompt};
        if (l->prompt==BLE_SM_IOACT_INPUT && c->method==CORDIAL_BLE_ENTER) io.passkey=c->number;
        else if (l->prompt==BLE_SM_IOACT_NUMCMP && c->method==CORDIAL_BLE_CONFIRM) io.numcmp_accept=1;
        else if (l->prompt==BLE_SM_IOACT_DISP && c->method==CORDIAL_BLE_DISPLAY) return;
        else { fail(l,CORDIAL_BLE_AUTH);return; }
        status=ble_sm_inject_io(l->connection,&io);
        if (status) fail(l,CORDIAL_BLE_AUTH);
        return;
    }
    void *arg=(void *)(uintptr_t)c->request;
    switch(c->kind) {
    case CORDIAL_BLE_SERVICES:
        if(c->enabled) {
            ble_uuid16_t uuid=BLE_UUID16_INIT(c->number);
            status=ble_gattc_disc_svc_by_uuid(l->connection,&uuid.u,service_callback,arg);
        } else status=ble_gattc_disc_all_svcs(l->connection,service_callback,arg);
        break;
    case CORDIAL_BLE_INCLUDES:
        l->read_request=c->request;l->read_found=false;
        l->include_last=c->start-1;l->include_end=c->end;
        status=read_includes(l->connection,c->start,c->end,arg);
        if(status) l->read_request=0;
        break;
    case CORDIAL_BLE_CHARACTERISTICS:status=ble_gattc_disc_all_chrs(l->connection,c->start,c->end,characteristic_callback,arg);break;
    case CORDIAL_BLE_DESCRIPTORS:status=ble_gattc_disc_all_dscs(l->connection,c->start-1,c->end,descriptor_callback,arg);break;
    case CORDIAL_BLE_READ:
        l->read_request=c->request;l->read_length=0;
        status=ble_gattc_read_long(l->connection,c->handle,0,read_callback,arg);
        if(status) l->read_request=0;
        break;
    case CORDIAL_BLE_READ_UUID: {
        ble_uuid16_t uuid=BLE_UUID16_INIT(c->number);
        l->read_request=c->request;l->read_found=false;
        status=ble_gattc_read_by_uuid(l->connection,1,0xffff,&uuid.u,uuid_callback,arg);
        if(status) { l->read_request=0;complete_uuid(c->request,status);return; }
        break;
    }
    case CORDIAL_BLE_SUBSCRIBE: {
        uint8_t value[2]={c->enabled ? 2:1,0};
        status=ble_gattc_write_flat(l->connection,c->start,value,2,write_callback,arg);break;
    }
    case CORDIAL_BLE_WRITE:
        if(c->response && c->length > l->mtu - 3) {
            struct os_mbuf *value=ble_hs_mbuf_from_flat(c->data,c->length);
            if(!value) status=BLE_HS_ENOMEM;
            else status=ble_gattc_write_long(l->connection,c->handle,0,value,write_callback,arg);
        }
        else if(c->response) status=ble_gattc_write_flat(l->connection,c->handle,c->data,c->length,write_callback,arg);
        else { status=ble_gattc_write_no_rsp_flat(l->connection,c->handle,c->data,c->length);complete(c->request,status);return; }
        break;
    default:status=BLE_HS_ENOTSUP;
    }
    if(status) complete(c->request,status);
}
static bool changes_privacy(const cordial_ble_command *c) {
    if(c->kind==CORDIAL_BLE_FORGET) {
        ble_addr_t p=address(c->peer);
        union ble_store_key key={0};union ble_store_value value;key.sec.peer_addr=p;
        int status=cordial_bonds_read(BLE_STORE_OBJ_TYPE_PEER_SEC,&key,&value);
        if(status && status!=BLE_HS_ENOENT)return false;
        return cordial_bonds_dirty(&p) || (!status && value.sec.irk_present);
    }
    if(c->kind!=CORDIAL_BLE_IMPORT || c->length!=145 || c->data[8]!=2 || c->data[9]>1)return false;
    ble_addr_t p={.type=c->data[9]};for(unsigned i=0;i<6;i++)p.val[i]=c->data[15-i];
    struct ble_gap_conn_desc live;
    return (!cordial_bonds_same_privacy(c->data,c->length) || cordial_bonds_dirty(&p)) &&
        ble_gap_conn_find_by_addr(&p,&live)!=0;
}
static void process_commands(struct ble_npl_event *event) {
    (void)event;cordial_ble_command c;
    bool refused=reconcile_create();
    while (xQueuePeek(commands,&c,0)==pdTRUE) {
        if(is_synced && changes_privacy(&c)) {
            int status=0;
            if(auto_active) {
                status=cancel_auto();
                if(!status) {
                    // Keep this command queued until the initiator retires.
                    goto wake;
                }
            } else if(ble_gap_conn_active())status=BLE_HS_EBUSY;
            if(status) {
                xQueueReceive(commands,&c,0);bond_complete(&c,status);
                continue;
            }
        }
        xQueueReceive(commands,&c,0);
        command(&c);
    }
    refused|=resume_radio();
wake:
    update_radio_wake(refused);
    // HCI can install an ACL without a GAP callback until feature exchange ends.
    if(!ble_npl_callout_is_active(&create_timeout) && ble_gap_conn_active() && (auto_active || started_link()))
        ble_npl_callout_reset(&create_timeout,ble_npl_time_ms_to_ticks32(1000));
}
static void synced(void) {
    int status=ble_hs_util_ensure_addr(0);
    cordial_ble_event e={.kind=CORDIAL_BLE_READY};
    if(status || !bonds(NULL)) {
        e.kind=CORDIAL_BLE_FAILED;e.code=CORDIAL_BLE_STORAGE;
    }
    is_synced=e.kind==CORDIAL_BLE_READY;
    emit(&e);
}
static void reset(int reason) {
    (void)reason;is_synced=false;scan_id=running_scan=0;scan_unresolved=false;
    reconnect_count=0;auto_active=auto_cancel=auto_dirty=auto_consumed=false;incoming.attempt=0;incoming.handle=BLE_HS_CONN_HANDLE_NONE;
    ble_npl_callout_stop(&incoming_timeout);
    ble_npl_callout_stop(&lengthening_timer);
    ble_npl_callout_stop(&create_timeout);create_waiting=false;
    update_radio_wake(false);
    clear_auto_retry();
    cordial_bonds_clear();
    bool stored=bonds(NULL);
    // NimBLE reports established disconnects before reset_cb. Retire any
    // remaining initiation as well, before the shared Restarting event.
    for(unsigned i=0;i<MYNEWT_VAL(BLE_MAX_CONNECTIONS);i++) if(links[i].token) {
        cordial_ble_event e={.kind=CORDIAL_BLE_DISCONNECTED,.token=links[i].token,
            .code=stored ? CORDIAL_BLE_RADIO:CORDIAL_BLE_STORAGE};emit(&e);memset(&links[i],0,sizeof(links[i]));
    }
    cordial_ble_event e={.kind=stored ? CORDIAL_BLE_RESTARTING:CORDIAL_BLE_FAILED,.code=stored ? CORDIAL_BLE_RADIO:CORDIAL_BLE_STORAGE};emit(&e);
    schedule_radio();
}
static uint8_t local_irk[16];
void cordial_ble_identity(const uint8_t *irk) { for(unsigned i=0;i<16;i++)local_irk[i]=irk[15-i]; }
static int generate_key(uint8_t kind,struct ble_store_gen_key *key,uint16_t handle) {
    (void)handle;
    if(kind!=BLE_STORE_GEN_KEY_IRK)return BLE_HS_ENOTSUP;
    memcpy(key->irk,local_irk,16);return 0;
}
static int store_status(struct ble_store_status_event *event,void *arg) { (void)event;(void)arg;return BLE_HS_ENOMEM; }
static void run(void *arg) { (void)arg;nimble_port_run();nimble_port_freertos_deinit(); }
int cordial_ble_start(cordial_ble_emit callback) {
    emit=callback;
    commands=xQueueCreate(8,sizeof(cordial_ble_command));
    if(!commands)return CORDIAL_BLE_CAPACITY;
    if(nimble_port_init()) return CORDIAL_BLE_RADIO;
    ble_svc_gap_init();
    if(ble_svc_gap_device_name_set("Cordial")) return CORDIAL_BLE_RADIO;
    ble_npl_event_init(&command_event,process_commands,NULL);
    if(ble_npl_callout_init(&auto_retry,nimble_port_get_dflt_eventq(),auto_retry_expired,NULL))return CORDIAL_BLE_RADIO;
    if(ble_npl_callout_init(&lengthening_timer,nimble_port_get_dflt_eventq(),lengthening_expired,NULL))return CORDIAL_BLE_RADIO;
    if(ble_npl_callout_init(&radio_wake,nimble_port_get_dflt_eventq(),wake_radio,NULL))return CORDIAL_BLE_RADIO;
    if(ble_npl_callout_init(&create_timeout,nimble_port_get_dflt_eventq(),create_timer_expired,NULL))return CORDIAL_BLE_RADIO;
    ble_npl_callout_init(&incoming_timeout,nimble_port_get_dflt_eventq(),incoming_expired,NULL);
    ble_hs_cfg.sync_cb=synced;ble_hs_cfg.reset_cb=reset;ble_hs_cfg.store_status_cb=store_status;
    ble_hs_cfg.sm_io_cap=BLE_HS_IO_KEYBOARD_DISPLAY;ble_hs_cfg.sm_bonding=1;ble_hs_cfg.sm_sc=1;
    ble_hs_cfg.sm_our_key_dist=BLE_SM_PAIR_KEY_DIST_ENC | BLE_SM_PAIR_KEY_DIST_ID;
    ble_hs_cfg.sm_their_key_dist=BLE_SM_PAIR_KEY_DIST_ENC | BLE_SM_PAIR_KEY_DIST_ID;
    ble_store_config_init();
    ble_hs_cfg.store_gen_key_cb=generate_key;
    ble_hs_cfg.store_read_cb=cordial_bonds_read;
    ble_hs_cfg.store_write_cb=cordial_bonds_write;
    ble_hs_cfg.store_delete_cb=cordial_bonds_delete;
    ble_att_set_preferred_mtu(517);
    nimble_port_freertos_init(run);return CORDIAL_BLE_OK;
}
int cordial_ble_submit(const cordial_ble_command *c) {
    if (!commands || !c || xQueueSend(commands,c,0)!=pdTRUE) return CORDIAL_BLE_CAPACITY;
    ble_npl_eventq_put(nimble_port_get_dflt_eventq(),&command_event);return CORDIAL_BLE_OK;
}

// The bond is committed before promotion. Wait for queue space so admission
// cannot overtake the handoff or turn a saved bond into a failed pairing.
// The native task never waits for the application to consume its callbacks.
void cordial_ble_promote(uint32_t token) {
    cordial_ble_command c={.kind=CORDIAL_BLE_PROMOTE,.token=token};
    xQueueSend(commands,&c,portMAX_DELAY);
    ble_npl_eventq_put(nimble_port_get_dflt_eventq(),&command_event);
}

unsigned cordial_ble_bond_capacity(void) { return MYNEWT_VAL(BLE_STORE_MAX_BONDS); }

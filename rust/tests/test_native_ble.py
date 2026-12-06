"""Run the binding's cache walks against the pinned SDK's public API semantics."""
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
PLATFORM = ROOT / "platforms/esp32s3/components/platform"


def run_c(source):
    with tempfile.TemporaryDirectory() as directory:
        cfile, binary = Path(directory, "test.c"), Path(directory, "test")
        cfile.write_text("#define MYNEWT_VAL(x) MYNEWT_VAL_ ## x\n"
                         "#define MYNEWT_VAL_BLE_MAX_CONNECTIONS 4\n"
                         "#define MYNEWT_VAL_BLE_STORE_MAX_BONDS 9\n"
                         + source)
        subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror",
                        "-I", str(ROOT / "platforms/esp32s3/components/platform"),
                        str(cfile), "-o", str(binary)], check=True)
        subprocess.run([str(binary)], check=True)


class CacheWalkTests(unittest.TestCase):
    def test_pairing_and_closing_links_hold_capacity(self):
        native = (ROOT / "platforms/esp32s3/components/platform/nimble.c").read_text()
        connect = native[native.index("    if (c->kind==CORDIAL_BLE_CONNECT) {"):
                         native.index("    if (!l || l->closing)")]
        accept = native[native.index("    if(c->kind==CORDIAL_BLE_ACCEPT) {"):
                        native.index("    if (c->kind==CORDIAL_BLE_SCAN)")]
        reject = native[native.index("static void reject_incoming("):
                        native.index("static void incoming_expired(")]
        adopt = native[native.index("    if (c->kind==CORDIAL_BLE_ADOPT)"):
                       native.index("    if (c->kind==CORDIAL_BLE_DISCONNECT)")]
        promote = native[native.index("void cordial_ble_promote("):
                         native.index("unsigned cordial_ble_bond_capacity(")]
        run_c(r'''
#include <assert.h>
#include <stdbool.h>
#include <string.h>
#include "ble.h"
#define BLE_HS_CONN_HANDLE_NONE 65535
#define BLE_HS_ENOTCONN 4
#define BLE_ERR_REM_USER_CONN_TERM 0x13
struct link {unsigned token,connection,create_interval,mtu;bool pairing,fast,adopted,closing;cordial_ble_peer peer;};
typedef struct link link;
static link links[MYNEWT_VAL(BLE_MAX_CONNECTIONS)];
static cordial_ble_event last;
static void emit(const cordial_ble_event *e) {last=*e;}
static struct {uint32_t attempt;uint16_t handle;bool fast;} incoming;
static uint16_t auto_interval;
static int incoming_timeout;
static unsigned terminated,accepted,timeout_stops,timeout_resets;
static bool auto_consumed;
static void schedule_radio(void) {assert(false);}
static int ble_gap_terminate(uint16_t handle,int reason) {
    assert(handle==42 && reason==BLE_ERR_REM_USER_CONN_TERM);
    terminated++;return 0;
}
static unsigned ble_npl_time_ms_to_ticks32(unsigned ms) {return ms;}
static void ble_npl_callout_reset(int *callout,unsigned ticks) {
    assert(callout==&incoming_timeout && ticks==5000);timeout_resets++;
}
static void ble_npl_callout_stop(int *callout) {assert(callout==&incoming_timeout);timeout_stops++;}
static void connected(link *l) {assert(l->connection==42);accepted++;}
''' + reject + r'''
static void command(const cordial_ble_command *c) {link *l=NULL;
    for(unsigned i=0;i<MYNEWT_VAL(BLE_MAX_CONNECTIONS);i++)
        if(links[i].token==c->token) l=&links[i];
''' + connect + accept + adopt + r'''
}
#define portMAX_DELAY 0xffffffffu
static int commands, command_event;
static cordial_ble_command queued[8];
static unsigned queued_count, waits, wakes;
static void drain_one(void) {
    assert(queued_count);command(&queued[0]);
    memmove(queued,queued+1,--queued_count*sizeof(*queued));
}
static int xQueueSend(int q,const cordial_ble_command *c,unsigned timeout) {
    assert(q==commands);
    if(queued_count==8) {
        if(timeout!=portMAX_DELAY)return 0;
        waits++;drain_one();
    }
    queued[queued_count++]=*c;return 1;
}
static int nimble_port_get_dflt_eventq(void) {return 1;}
static void ble_npl_eventq_put(int q,int *event) {assert(q==1 && event==&command_event);wakes++;}
''' + promote + r'''
int main(void) {
    cordial_ble_command c={.kind=CORDIAL_BLE_CONNECT};
    for(unsigned i=0;i<3;i++) {c.token=i+1;command(&c);assert(links[i].token==i+1);}
    c.token=9;c.pairing=1;c.fast=1;command(&c);assert(links[3].token==9 && links[3].pairing && links[3].fast);
    c.token=10;command(&c);assert(last.token==10 && last.code==CORDIAL_BLE_CAPACITY);
    c.token=11;c.pairing=0;command(&c);assert(last.token==11 && last.code==CORDIAL_BLE_CAPACITY);
    links[2].closing=true;last.token=0;command(&c);assert(last.token==11);
    memset(&links[2],0,sizeof links[2]);
    c.token=10;c.pairing=1;command(&c);assert(last.token==10 && !links[2].token);
    // Adoption leaves the pairing link in its slot.
    c.token=9;c.kind=CORDIAL_BLE_ADOPT;command(&c);assert(links[3].pairing && links[3].adopted);
    incoming.attempt=2;incoming.handle=42;incoming.fast=true;auto_interval=12;
    c=(cordial_ble_command){.kind=CORDIAL_BLE_ACCEPT,.token=11,.number=2};
    command(&c);assert(accepted==1 && !terminated && links[2].token==11);
    assert(links[2].fast && links[2].create_interval==12 && timeout_stops==1 && !timeout_resets);
    incoming.attempt=3;incoming.handle=42;c.token=12;c.number=3;command(&c);
    assert(terminated==1 && last.kind==CORDIAL_BLE_DISCONNECTED && last.token==12 && last.code==CORDIAL_BLE_CAPACITY);
    assert(!incoming.attempt && incoming.handle==42 && timeout_resets==1);
    links[2].closing=true;incoming.attempt=4;c.number=4;command(&c);assert(terminated==2 && timeout_resets==2);
    memset(&links[2],0,sizeof links[2]);
    incoming.attempt=5;c.number=5;incoming.handle=42;incoming.fast=false;command(&c);
    assert(accepted==2 && links[2].token==12 && !links[2].fast);
    last=(cordial_ble_event){0};
    incoming.attempt=6;incoming.handle=42;c.number=6;c.token=0;command(&c);
    assert(terminated==3 && accepted==2 && !last.kind);
    assert(!incoming.attempt && incoming.handle==42 && timeout_stops==5 && timeout_resets==3);
    c=(cordial_ble_command){.kind=CORDIAL_BLE_ADOPT,.token=9};command(&c);
    assert(links[3].adopted && links[3].pairing);
    // Queue pressure cannot lose promotion after a committed bond.
    for(unsigned i=0;i<8;i++)assert(xQueueSend(commands,&c,0));
    cordial_ble_promote(9);
    assert(waits==1 && wakes==1 && queued_count==8 && links[3].pairing);
    // A native disconnect can start before the application sees its callback.
    links[3].closing=true;
    while(queued_count)drain_one();
    assert(!links[3].pairing);
    c=(cordial_ble_command){.kind=CORDIAL_BLE_CONNECT,.token=13};command(&c);
    assert(last.token==13 && last.code==CORDIAL_BLE_CAPACITY);
    memset(&links[3],0,sizeof links[3]);command(&c);assert(links[3].token==13);
}
''')

    def test_preempted_discovery_resumes_without_restarting_cancelled_scans(self):
        native = (ROOT / "platforms/esp32s3/components/platform/nimble.c").read_text()
        stop = native[native.index("static int stop_scan(void)"):native.index("static int unpair_view(")]
        start = native[native.index("static int start_scan(void)"):native.index("static ble_addr_t scan_identity")]
        completed = native[native.index("    case BLE_GAP_EVENT_DISC_COMPLETE:"):native.index("    case BLE_GAP_EVENT_CONNECT:")]
        run_c(r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include "ble.h"
#define BLE_OWN_ADDR_PUBLIC 0
#define BLE_HS_FOREVER (-1)
#define BLE_HS_CONN_HANDLE_NONE 65535
#define BLE_GAP_EVENT_DISC_COMPLETE 1
#define BLE_HS_EPREEMPTED 2
static uint64_t scan_id;
static bool scan_unresolved, active, preempted, auto_active;
static void schedule_radio(void) {}
static int starts, failures, resolution=1, start_error;
static struct {uint32_t token;uint16_t connection;} links[MYNEWT_VAL(BLE_MAX_CONNECTIONS)];
struct ble_gap_disc_params {int itvl,window,filter_duplicates;};
struct ble_gap_event {int type;struct {int reason;} disc_complete;};
static int gap(struct ble_gap_event *,void *);
static int ble_gap_disc_active(void) {return active;}
static int ble_gap_disc_cancel(void) {active=false;return 0;}
static int ble_hs_pvcy_set_resolve_enabled(int enabled) {resolution=enabled;return 0;}
static int ble_gap_disc(int own,int duration,const struct ble_gap_disc_params *p,
                       int (*cb)(struct ble_gap_event *,void *),void *arg) {
    assert(!preempted && !resolution && own==BLE_OWN_ADDR_PUBLIC);
    assert(duration==BLE_HS_FOREVER && p->itvl && cb==gap && !arg);
    starts++;active=!start_error;return start_error;
}
static void emit(const cordial_ble_event *e) {assert(e->kind==CORDIAL_BLE_FAILED && e->code==CORDIAL_BLE_RADIO);failures++;}
''' + stop + start + r'''
static int gap(struct ble_gap_event *event,void *arg) {(void)arg;switch(event->type) {
''' + completed + r'''
}return 0;}
int main(void) {
    struct ble_gap_event event={.type=BLE_GAP_EVENT_DISC_COMPLETE,.disc_complete={BLE_HS_EPREEMPTED}};
    scan_id=9;assert(!start_scan() && active && starts==1);
    /* NimBLE clears preemption before DISC_COMPLETE. A key-list update stopped scanning. */
    preempted=true;active=false;preempted=false;
    assert(!gap(&event,0) && active && starts==2 && scan_unresolved);
    assert(!gap(&event,0) && starts==2); /* already active */
    active=false;scan_id=0;assert(!gap(&event,0) && starts==2); /* disabled */
    scan_id=10;event.disc_complete.reason=0;
    assert(!gap(&event,0) && starts==2); /* intentional cancel */
    event.disc_complete.reason=BLE_HS_EPREEMPTED;
    links[0].token=1;links[0].connection=BLE_HS_CONN_HANDLE_NONE;
    assert(!gap(&event,0) && starts==2); /* connection initiation owns the radio */
    links[0].connection=5;assert(!gap(&event,0) && starts==3 && active);
    active=false;start_error=7;
    assert(!gap(&event,0) && starts==4 && failures==1 && !scan_unresolved && resolution);
    return 0;
}
''')

    def test_interval_entitlements_reserve_room_for_every_remaining_slot(self):
        source = (PLATFORM / "nimble.c").read_text()
        family = source[source.index("enum { INTERVAL_FAST"):source.index("static const struct ble_gap_conn_params hid_connection")]
        policy = source[source.index("static unsigned interval_cost"):source.index("static uint16_t requested_interval")]
        run_c(r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
''' + family + policy + r'''
int main(void) {
    // Each row marks fast-class resident links by bit position.
    const struct {uint16_t residents[3];unsigned fast;uint16_t normal,quick;} cases[]={
        {{0},       0,12,6},
        {{24},      0,12,6},
        {{12},      0,24,6},
        {{12},      1,12,6},
        {{6},       0,24,12},
        {{6},       1,12,12},
        {{24,24},   0,12,12},
        {{12,24},   0,24,12},
        {{12,24},   1,12,12},
        {{6,24},    1,12,12},
        {{6,12},    3,24,24},
        {{6,12},    1,24,24},
        {{24,24,24},0,12,12},
        {{12,12,24},3,12,12},
        {{12,12,12},7,12,12},
        {{6,24,24}, 1,12,12},
        {{6,12,24}, 3,24,24},
    };
    for(unsigned i=0;i<sizeof cases/sizeof *cases;i++) {
        interval_load load={0};
        for(unsigned n=0;n<3 && cases[i].residents[n];n++)
            add_interval(&load,cases[i].residents[n],cases[i].fast & (1u<<n));
        assert(entitlement(load,false)==cases[i].normal);
        assert(entitlement(load,true)==cases[i].quick);
    }
}
''')

    def test_accept_list_waits_for_any_peer_and_serializes_scan_and_manual_connect(self):
        source = (ROOT / "platforms/esp32s3/components/platform/nimble.c").read_text()
        family = source[source.index("enum { INTERVAL_FAST"):source.index("static int gap(struct ble_gap_event *,void *);")]
        policy = source[source.index("static void fail("):source.index("static void resume_radio(void) {")]
        resume = source[source.index("static void resume_radio(void) {"):source.index("static void security_ready(")]
        connect = source[source.index("    case BLE_GAP_EVENT_CONNECT:"):source.index("    case BLE_GAP_EVENT_DISCONNECT: {")]
        wrapper = source[source.index("static int auto_gap(struct ble_gap_event *event"):source.index("static int gap(struct ble_gap_event *event")]
        expired = source[source.index("static void reject_incoming("):source.index("// The controller schedules")]
        settle_states = source[source.index("enum { SETTLE_IDLE"):source.index("typedef struct {", source.index("enum { SETTLE_IDLE"))]
        request = source[source.index("static int timing_request("):source.index("static int auto_gap(struct ble_gap_event *event")]
        callbacks = source[source.index("    case BLE_GAP_EVENT_DISCONNECT: {"):source.index("    case BLE_GAP_EVENT_ENC_CHANGE: {")]
        reconnect = source[source.index("    if(c->kind==CORDIAL_BLE_RECONNECT)"):source.index("    if(c->kind==CORDIAL_BLE_ACCEPT)")]
        scan = source[source.index("    if (c->kind==CORDIAL_BLE_SCAN) {"):source.index("    if(c->kind==CORDIAL_BLE_IMPORT || c->kind==CORDIAL_BLE_EXPORT)")]
        lifecycle = source[source.index("static void synced("):source.index("static uint8_t local_irk")]
        run_c(r'''
#include <assert.h>
#include <stdbool.h>
#include <string.h>
#include "ble.h"
#define BLE_HS_CONN_HANDLE_NONE 65535
#define BLE_OWN_ADDR_PUBLIC 0
#define BLE_HS_FOREVER (-1)
#define BLE_HS_ENOTCONN 4
#define BLE_HS_EALREADY 3
#define BLE_HS_ENOMEM 6
#define BLE_HS_HCI_ERR(x) ((x) ? 0x200+(x):0)
#define BLE_ERR_MEM_CAPACITY 7
#define BLE_ERR_CONN_LIMIT 9
#define BLE_ERR_CMD_DISALLOWED 12
#define BLE_ERR_CONN_REJ_RESOURCES 13
#define BLE_HS_EAPP 1
#define BLE_HS_EPREEMPTED 2
#define BLE_ERR_REM_USER_CONN_TERM 0x13
#define BLE_ERR_CONN_PARMS 0x3b
#define BLE_GAP_INITIAL_CONN_LATENCY 0
#define BLE_GAP_INITIAL_SUPERVISION_TIMEOUT 256
#define BLE_GAP_INITIAL_CONN_MIN_CE_LEN 0
#define BLE_GAP_INITIAL_CONN_MAX_CE_LEN 0
typedef struct {uint8_t type,val[6];} ble_addr_t;
''' + settle_states + r'''
typedef struct {uint32_t token;uint16_t connection,interval,create_interval;cordial_ble_peer peer;
    uint8_t error,settling;bool started,pairing,fast,closing,reported;} link;
static link links[MYNEWT_VAL(BLE_MAX_CONNECTIONS)];
static bool is_synced=true,auto_active,auto_cancel,auto_dirty,auto_consumed;
static unsigned reconnect_count,auto_retry_delay_ms;
static bool auto_retry_pending,scheduled;
static ble_addr_t reconnect_peers[MYNEWT_VAL(BLE_STORE_MAX_BONDS)-1];
static bool reconnect_fast[MYNEWT_VAL(BLE_STORE_MAX_BONDS)-1];
static uint64_t scan_id;
static struct {uint32_t attempt;uint16_t handle;bool fast;} incoming={.handle=BLE_HS_CONN_HANDLE_NONE};
static uint32_t next_attempt,auto_attempt,auto_retry_deadline,now,expiry;
static uint32_t lengthening_deadline,lengthening_expiry;
static uint16_t auto_interval,auto_retry_interval;
static int incoming_timeout,auto_retry,scans,cancels,connects,programmed,failures,offers,terminated,cancel_error,start_error;
static int lengthening_timer;
static unsigned disconnects,restarts,ready,bonds_clears;
static unsigned incoming_resets;
static bool incoming_armed;
static cordial_ble_event last_disconnect;
static bool scan_unresolved,armed,timer_error,lengthening_armed,host_locked;
static uint16_t resident_intervals[32],last_interval;
static bool manual, scanning, cancelling, initiating=true;
static int direct_error, updates, update_error;
static uint32_t direct_token=7;
struct ble_gap_upd_params {uint16_t itvl_min,itvl_max,latency,supervision_timeout,min_ce_len,max_ce_len;};
enum {BLE_GAP_EVENT_CONNECT,BLE_GAP_EVENT_DISCONNECT,BLE_GAP_EVENT_CONN_UPDATE,
      BLE_GAP_EVENT_CONN_UPDATE_REQ,BLE_GAP_EVENT_L2CAP_UPDATE_REQ,BLE_GAP_EVENT_REATTEMPT_COUNT};
struct ble_gap_event {
    int type;
    struct {int status;uint16_t conn_handle;} connect,conn_update;
    struct {struct {uint16_t conn_handle;} conn;int reason;} disconnect;
    struct {uint16_t conn_handle;const struct ble_gap_upd_params *peer_params;
        struct ble_gap_upd_params *self_params;} conn_update_req;
};
struct ble_npl_event {int unused;};
struct ble_gap_conn_desc {ble_addr_t peer_id_addr;uint16_t conn_itvl,conn_latency,supervision_timeout;};
struct ble_gap_conn_params {uint16_t scan_itvl,scan_window,itvl_min,itvl_max,latency,supervision_timeout,min_ce_len,max_ce_len;};
''' + family + r'''
typedef uint32_t ble_npl_time_t;
static int gap(struct ble_gap_event *,void *);
static int auto_gap(struct ble_gap_event *,void *);
static link *by_handle(uint16_t handle) {
    for(unsigned i=0;i<MYNEWT_VAL(BLE_MAX_CONNECTIONS);i++)
        if(links[i].token && links[i].connection==handle)return &links[i];
    return NULL;
}
static ble_addr_t address(cordial_ble_peer p) {ble_addr_t a={.type=p.random};memcpy(a.val,p.address,6);return a;}
static cordial_ble_peer peer(ble_addr_t p) {cordial_ble_peer a={.random=p.type};memcpy(a.address,p.val,6);return a;}
static int stop_error;
static int stop_scan(void){scanning=false;return stop_error;}
static int start_scan(void){assert(!auto_active);scans++;scanning=true;return 0;}
static int ble_gap_conn_active(void){return initiating;}
static int ble_gap_conn_cancel(void){assert(auto_active && !cancelling);cancelling=!cancel_error;cancels++;return cancel_error;}
static int ble_gap_wl_set(const ble_addr_t *peers,unsigned count){assert(count==2 && peers[0].val[0]==1 && peers[1].val[0]==2);programmed++;return 0;}
static int ble_gap_connect(int own,const ble_addr_t *p,int timeout,const struct ble_gap_conn_params *params,
                           int (*cb)(struct ble_gap_event *,void *),void *arg){
    assert(!scanning && !cancelling && own==0 && params->itvl_min==params->itvl_max);
    assert(!params->latency && params->supervision_timeout==BLE_GAP_INITIAL_SUPERVISION_TIMEOUT);
    if(p){assert(timeout==30000 && arg==(void *)(uintptr_t)direct_token && cb==gap);manual=true;}
    else {assert(timeout==BLE_HS_FOREVER && arg==(void *)(uintptr_t)auto_attempt && cb==auto_gap);manual=false;}
    last_interval=params->itvl_min;
    connects++;return manual ? direct_error:start_error;
}
static void schedule_radio(void){scheduled=true;}
static int ble_gap_terminate(uint16_t handle,int reason) {
    assert(handle==42 && reason==BLE_ERR_REM_USER_CONN_TERM);
    terminated++;return 0;
}
static void ble_hs_lock(void) {assert(!host_locked);host_locked=true;}
static void ble_hs_unlock(void) {assert(host_locked);host_locked=false;}
static void ble_gap_conn_foreach_handle(int (*cb)(uint16_t,void *),void *arg){
    assert(host_locked);
    for(unsigned handle=0;handle<32;handle++)
        if(resident_intervals[handle] && cb(handle,arg))return;
    if(incoming.handle==42)cb(42,arg);
}
static int ble_gap_conn_find(uint16_t handle,struct ble_gap_conn_desc *desc){
    assert(!host_locked);
    *desc=(struct ble_gap_conn_desc){0};
    if(handle==42){desc->peer_id_addr=reconnect_peers[1];desc->conn_itvl=last_interval;return 0;}
    if(handle>=32 || !resident_intervals[handle])return BLE_HS_ENOTCONN;
    desc->conn_itvl=resident_intervals[handle];desc->conn_latency=3;desc->supervision_timeout=300;return 0;
}
static int ble_gap_update_params(uint16_t handle,const struct ble_gap_upd_params *params) {
    assert(handle==10 && params->itvl_min==12 && params->itvl_max==12);
    assert(params->latency==3 && params->supervision_timeout==300);
    updates++;
    return update_error;
}
static unsigned ble_npl_time_ms_to_ticks32(unsigned ms){return ms;}
static unsigned ble_npl_time_get(void){return now;}
static void ble_npl_callout_stop(int *callout){
    if(callout==&auto_retry)armed=false;
    else if(callout==&lengthening_timer)lengthening_armed=false;
    else {assert(callout==&incoming_timeout);incoming_armed=false;}
}
static int ble_npl_callout_reset(int *callout,unsigned ticks){
    if(callout==&auto_retry && timer_error)return 1;
    if(callout==&auto_retry){assert(!armed && ticks>=250 && ticks<=4000);armed=true;expiry=now+ticks;}
    else if(callout==&lengthening_timer){
        assert(!lengthening_armed && ticks==2000);lengthening_armed=true;lengthening_expiry=now+ticks;
    }
    else {
        assert(callout==&incoming_timeout && ticks==5000);incoming_armed=true;incoming_resets++;
    }
    return 0;
}
static bool bonds(const ble_addr_t *p){assert(!p);return true;}
static void cordial_bonds_clear(void){bonds_clears++;}
static int ble_hs_util_ensure_addr(int v){assert(!v);return 0;}
static uint8_t security_error(int status){(void)status;return CORDIAL_BLE_CONNECTION;}
static void emit(const cordial_ble_event *e){
    if(e->kind==CORDIAL_BLE_FAILED){failures++;return;}
    if(e->kind==CORDIAL_BLE_DISCONNECTED){last_disconnect=*e;disconnects++;return;}
    if(e->kind==CORDIAL_BLE_RESTARTING){restarts++;return;}
    if(e->kind==CORDIAL_BLE_READY){ready++;return;}
    assert(e->kind==CORDIAL_BLE_INCOMING && e->number==(unsigned)offers+1 && e->peer.address[0]==2);offers++;
}
''' + policy + resume + expired + request + wrapper + lifecycle + r'''
static void connected(link *l) {(void)l;assert(false);}
static void set_reconnect(const cordial_ble_command *c) {
''' + reconnect + r'''
}
static void set_scan(const cordial_ble_command *c) {
''' + scan + r'''
}
static int gap(struct ble_gap_event *event,void *arg) {
    link *l=NULL;
    for(unsigned i=0;arg && i<MYNEWT_VAL(BLE_MAX_CONNECTIONS);i++)
        if(links[i].token==(uint32_t)(uintptr_t)arg)l=&links[i];
    switch(event->type) {
''' + connect + callbacks + r'''
    case BLE_GAP_EVENT_CONN_UPDATE_REQ:
    case BLE_GAP_EVENT_L2CAP_UPDATE_REQ:return timing_request(event,l);
    default:break;
    }
    assert(false);return 0;
}
static void cancelled(void){
    struct ble_gap_event e={.connect={.status=BLE_HS_EAPP}};
    cancelling=false;gap(&e,NULL);resume_radio();
}
static void serializes_operations(void){
    resume_radio();assert(!connects && !programmed); // No eligible peers.
    reconnect_count=2;reconnect_peers[0].val[0]=1;reconnect_peers[1].val[0]=2;
    is_synced=false;resume_radio();resume_radio();assert(!connects && !programmed);
    is_synced=true;
    resume_radio();assert(auto_active && connects==1 && programmed==1 && !manual);
    resume_radio();assert(connects==1 && programmed==1);
    scan_id=9;resume_radio();assert(cancels==1 && scans==0);
    resume_radio();assert(cancels==1 && scans==0 && connects==1);
    cancelled();assert(scans==1 && !auto_active);
    scan_id=0;resume_radio();assert(auto_active && connects==2);
    links[0]=(link){.token=7,.connection=BLE_HS_CONN_HANDLE_NONE};
    resume_radio();assert(cancels==2 && connects==2);
    cancelled();assert(manual && connects==3 && links[0].started);
    links[0].token=0;resume_radio();assert(auto_active && connects==4);
    scan_id=9;cancel_error=BLE_HS_HCI_ERR(BLE_ERR_CMD_DISALLOWED);
    resume_radio();assert(auto_active && auto_cancel && !failures && is_synced);
    scan_id=0;cancel_error=0;
    struct ble_gap_event e={.connect={.conn_handle=42}};
    gap(&e,NULL);assert(offers==1 && incoming.attempt==1 && incoming.handle==42 && !auto_active);
    assert(incoming_armed && incoming_resets==1);
    resume_radio();assert(connects==4); // Wait for application admission.
    links[0]=(link){.token=7,.connection=BLE_HS_CONN_HANDLE_NONE};
    resume_radio();assert(connects==4 && !links[0].started); // Late auto success fences manual Connect.
    links[0].token=0;
    incoming_expired(NULL);assert(terminated==1 && !incoming.attempt && incoming_armed && incoming_resets==2);
    incoming_expired(NULL);assert(terminated==2 && !incoming.attempt && incoming_armed && incoming_resets==3);
    resume_radio();assert(connects==4); // Wait for the rejected ACL to retire.
    e.type=BLE_GAP_EVENT_DISCONNECT;e.disconnect.conn.conn_handle=42;gap(&e,NULL);resume_radio();
    assert(auto_active && connects==5 && !incoming_armed); // Same desired list rearms after expiry.
    e.type=BLE_GAP_EVENT_CONNECT;e.connect.status=123;gap(&e,NULL);resume_radio();
    assert(auto_active && connects==6 && is_synced); // Terminal initiation failure retries.
    scan_id=9;cancel_error=BLE_HS_EALREADY;resume_radio();resume_radio();
    assert(auto_active && auto_cancel && connects==6 && !scanning && is_synced);
    e.connect.status=0;gap(&e,NULL);resume_radio();
    assert(!auto_active && incoming.attempt==2 && offers==2 && connects==6);
    // A new attempt disconnects before delayed CONNECT. A previous auto link's
    // disconnect must not retire the new initiator.
    scan_id=0;cancel_error=0;incoming.attempt=0;incoming.handle=BLE_HS_CONN_HANDLE_NONE;auto_consumed=false;
    resume_radio();assert(auto_active && connects==7);
    e.type=BLE_GAP_EVENT_DISCONNECT;e.disconnect.conn.conn_handle=99;
    auto_gap(&e,(void *)(uintptr_t)(auto_attempt-1));assert(auto_active);
    auto_gap(&e,(void *)(uintptr_t)auto_attempt);assert(!auto_active);
    resume_radio();assert(auto_active && connects==8);
    // Two ordinary links and one pairing leave one BLE connection available.
    auto_active=false;
    for(unsigned i=0;i<3;i++) links[i]=(link){.token=20+i,.connection=20+i,.pairing=i==2};
    resume_radio();assert(auto_active && connects==9);
    auto_active=false;links[3]=(link){.token=23,.connection=23,.closing=true};
    resume_radio();resume_radio();assert(!auto_active && connects==9);
    memset(&links[3],0,sizeof links[3]);
    resume_radio();assert(auto_active && connects==10);
    auto_active=false;
    assert(!failures);
}
static void give_targets(bool enabled,bool first_fast,bool second_fast) {
    const cordial_ble_target peers[2]={{{{1},0},first_fast},{{{2},0},second_fast}};
    cordial_ble_command c={.kind=CORDIAL_BLE_RECONNECT,.length=enabled ? sizeof(peers):0};
    memcpy(c.data,peers,sizeof(peers));set_reconnect(&c);
}
static void give_list(bool enabled) {give_targets(enabled,false,false);}
static void run_scheduled(void) {
    assert(scheduled);scheduled=false;recover_create();resume_radio();
}
static void assert_backoff(unsigned ms) {
    assert(auto_retry_pending && armed && expiry-now==ms && !auto_active);
    assert(reconnect_count==2 && is_synced && !failures && !bonds_clears);
    int before=connects;
    resume_radio();resume_radio();
    assert(connects==before);
    scheduled=false;
}
static void expire_retry(void) {
    assert(armed);
    now=expiry;armed=false;auto_retry_expired(NULL);
    assert(!auto_retry_pending);
    run_scheduled();
}
static void notify_reattempt(void) {
    struct ble_gap_event event={.type=BLE_GAP_EVENT_REATTEMPT_COUNT};
    auto_gap(&event,(void *)(uintptr_t)auto_attempt);
    assert(scheduled && auto_active);
}
static void lost_auto_reattempt_defers_retry(void) {
    memset(links,0,sizeof links);memset(resident_intervals,0,sizeof resident_intervals);
    links[0]=(link){.token=20,.connection=10,.interval=12};
    resident_intervals[10]=12;
    give_targets(true,true,false);
    resume_radio();assert(auto_active && last_interval==6);
    scheduled=false;
    int starts=connects;
    unsigned lost=disconnects;

    notify_reattempt();run_scheduled();
    assert(auto_active && !armed && connects==starts);

    notify_reattempt();initiating=false;run_scheduled();
    assert_backoff(250);
    assert(links[0].token==20 && links[0].connection==10 && disconnects==lost);
    initiating=true;expire_retry();
    assert(auto_active && !manual && last_interval==6 && connects==starts+1);

    notify_reattempt();initiating=false;resident_intervals[13]=12;run_scheduled();
    assert(auto_active && !armed && connects==starts+1);
    resident_intervals[13]=0;
    struct ble_gap_event drop={.type=BLE_GAP_EVENT_DISCONNECT,.disconnect={.conn={.conn_handle=13}}};
    auto_gap(&drop,(void *)(uintptr_t)(auto_attempt-1));run_scheduled();
    assert_backoff(500);
    assert(links[0].token==20 && links[0].connection==10 && disconnects==lost);
    give_list(false);initiating=true;
}
static void reattempt_ends_pending_cancel(void) {
    give_list(true);
    for(int round=0;round<4;round++) {
        bool direct=round&1,reissued=round&2;
        resume_radio();assert(auto_active && !manual && !auto_retry_pending);
        // The ACL exists before CONNECT, so the cancel finds no create.
        initiating=false;resident_intervals[13]=12;
        if(direct)links[1]=(link){.token=7,.connection=BLE_HS_CONN_HANDLE_NONE};
        else scan_id=9;
        cancel_error=BLE_HS_EALREADY;
        scheduled=true;run_scheduled();
        assert(auto_active && auto_cancel && !scanning && !links[1].started);
        int sent=cancels,starts=connects,scanned=scans;
        cancel_error=0;resident_intervals[13]=0;initiating=reissued;
        notify_reattempt();run_scheduled();
        if(reissued) {
            assert(auto_active && auto_cancel && cancelling && cancels==sent+1);
            cancelled();
        } else assert(cancels==sent && auto_retry_pending && armed);
        assert(!auto_active && !auto_cancel && !failures);
        assert(scans==scanned+!direct && scanning==!direct && connects==starts+direct);
        assert(!direct || (manual && links[1].started));
        scan_id=0;stop_scan();memset(&links[1],0,sizeof links[1]);initiating=true;
        if(!reissued)expire_retry();
    }
    give_list(false);
}
static void lost_direct_create_restarts(void) {
    memset(links,0,sizeof links);memset(resident_intervals,0,sizeof resident_intervals);
    links[0]=(link){.token=7,.connection=BLE_HS_CONN_HANDLE_NONE,.create_interval=24};
    resume_radio();assert(manual && links[0].started && last_interval==24);
    scheduled=false;
    int starts=connects;
    unsigned lost=disconnects;
    struct ble_gap_event event={.type=BLE_GAP_EVENT_REATTEMPT_COUNT};
    struct ble_gap_event drop={.type=BLE_GAP_EVENT_DISCONNECT,.disconnect={.conn={.conn_handle=13}}};

    // A create whose link has closed has nothing to restart.
    gap(&event,(void *)(uintptr_t)8);assert(!scheduled);

    // NimBLE reissued the create.
    gap(&event,(void *)(uintptr_t)7);run_scheduled();
    assert(links[0].started && connects==starts);

    // The ACL has not reported CONNECT.
    gap(&event,(void *)(uintptr_t)7);initiating=false;resident_intervals[13]=12;run_scheduled();
    assert(links[0].started && connects==starts);

    // Its early disconnect leaves no create.
    resident_intervals[13]=0;manual=false;last_interval=0;
    gap(&drop,(void *)(uintptr_t)7);run_scheduled();
    assert(links[0].started && manual && last_interval==24 && connects==starts+1 && disconnects==lost);

    // Every link that lost its create restarts, first link first.
    links[1]=(link){.token=9,.connection=BLE_HS_CONN_HANDLE_NONE,.started=true};
    gap(&event,(void *)(uintptr_t)7);run_scheduled();
    assert(links[0].started && !links[1].started && connects==starts+2 && disconnects==lost);

    // A closing link reports its disconnect instead.
    links[0].closing=true;
    gap(&event,(void *)(uintptr_t)7);direct_token=9;run_scheduled();
    assert(!links[0].token && disconnects==lost+1);
    assert(last_disconnect.token==7 && last_disconnect.code==CORDIAL_BLE_OK);
    assert(links[1].started && connects==starts+3);

    // A refused restart fails the link.
    gap(&event,(void *)(uintptr_t)9);direct_error=BLE_HS_EALREADY;run_scheduled();
    assert(connects==starts+4 && disconnects==lost+2 && !links[1].token);
    assert(last_disconnect.token==9 && last_disconnect.code==CORDIAL_BLE_CONNECTION);
    direct_error=0;direct_token=7;initiating=true;scheduled=false;
}
static void retry_preserves_residents(void) {
    assert(BLE_HS_HCI_ERR(BLE_ERR_CONN_REJ_RESOURCES)==525);
    assert(resource_refusal(525) && resource_refusal(0x209) && resource_refusal(0x207) && resource_refusal(BLE_HS_ENOMEM));
    assert(!resource_refusal(0) && !resource_refusal(0x203));
    memset(links,0,sizeof(links));
    give_list(true);
    links[0]=(link){.token=20,.connection=10};
    links[1]=(link){.token=21,.connection=11,.interval=6};
    links[2]=(link){.token=22,.connection=12};
    resident_intervals[10]=20;resident_intervals[11]=resident_intervals[12]=6;
    start_error=525;resume_radio();
    assert(last_interval==24);
    assert_backoff(250);
    assert(!disconnects && links[0].token==20 && links[1].token==21 && links[2].token==22);

    // Explicit operations take precedence and use the same measured load.
    int scans_before=scans;
    scan_id=9;resume_radio();assert(scans==scans_before+1 && armed);
    scan_id=0;stop_scan();
    links[3]=(link){.token=7,.connection=BLE_HS_CONN_HANDLE_NONE};
    resume_radio();assert(manual && links[3].started && last_interval==24 && armed);
    links[3]=(link){0};
    give_list(true);assert_backoff(250);

    // The deadline alone wakes the radio, without a new command or GAP event.
    now=expiry-1;auto_retry_expired(NULL);assert(!scheduled && armed);
    start_error=0;expire_retry();
    assert(auto_active && !manual && last_interval==24);
    struct ble_gap_event e={.connect={.status=525}};
    auto_gap(&e,(void *)(uintptr_t)(auto_attempt-1));assert(auto_active && !armed);
    auto_gap(&e,(void *)(uintptr_t)auto_attempt);assert_backoff(500);

    // Only a confirmed increase on a resident connection releases the delay.
    struct ble_gap_event update={.type=BLE_GAP_EVENT_CONN_UPDATE,.conn_update={.conn_handle=11}};
    gap(&update,NULL);assert(!scheduled && armed);
    resident_intervals[11]=12;
    update.conn_update.status=1;gap(&update,NULL);assert(!scheduled && armed);
    update.conn_update.status=0;gap(&update,NULL);
    assert(!armed && !auto_retry_pending);
    run_scheduled();assert(auto_active);
    auto_gap(&e,(void *)(uintptr_t)auto_attempt);assert_backoff(1000);

    // A callback for an unknown handle is not resident relief.
    struct ble_gap_event drop={.type=BLE_GAP_EVENT_DISCONNECT,.disconnect={.conn={.conn_handle=99}}};
    gap(&drop,NULL);run_scheduled();assert_backoff(1000);
    drop.disconnect.conn.conn_handle=10;resident_intervals[10]=0;
    gap(&drop,NULL);assert(disconnects==1 && !links[0].token && !armed);
    run_scheduled();assert(auto_active);
    auto_gap(&e,(void *)(uintptr_t)auto_attempt);assert_backoff(2000);
    expire_retry();assert(auto_active);
    auto_gap(&e,(void *)(uintptr_t)auto_attempt);assert_backoff(4000);
    expire_retry();assert(auto_active);
    auto_gap(&e,(void *)(uintptr_t)auto_attempt);assert_backoff(4000);

    give_list(false);auto_retry_expired(NULL);resume_radio();
    assert(!reconnect_count && !armed && !auto_retry_pending && !auto_retry_delay_ms && !scheduled);
    assert(!failures && links[1].token==21 && links[2].token==22);

    // A slot whose handle is no longer in NimBLE does not count as a link.
    resident_intervals[11]=0;
    resident_intervals[12]=24;
    give_list(true);resume_radio();assert(auto_active && last_interval==12);
    auto_gap(&e,(void *)(uintptr_t)auto_attempt);assert_backoff(250);
    links[3]=(link){.token=7,.connection=BLE_HS_CONN_HANDLE_NONE};
    resume_radio();assert(manual && last_interval==12 && armed);
    links[3]=(link){0};
    expire_retry();assert(auto_active && last_interval==24);
    auto_gap(&e,(void *)(uintptr_t)auto_attempt);assert_backoff(500);
    expire_retry();assert(auto_active);
    struct ble_gap_event connected={.connect={.conn_handle=42}};
    auto_gap(&connected,(void *)(uintptr_t)auto_attempt);
    assert(incoming.attempt && !auto_retry_delay_ms && !armed);
    drop.disconnect.conn.conn_handle=42;gap(&drop,NULL);
    run_scheduled();assert(auto_active && last_interval==12);
    auto_gap(&e,(void *)(uintptr_t)auto_attempt);assert_backoff(250);

    // Timer failure leaves the live keyboard available until a link event wakes the retry.
    give_list(false);give_list(true);timer_error=true;start_error=525;resume_radio();
    assert(auto_retry_pending && !armed && !failures && reconnect_count==2 && links[2].token==22);
    timer_error=false;drop.disconnect.conn.conn_handle=12;resident_intervals[12]=0;
    gap(&drop,NULL);assert(!auto_retry_pending && scheduled);
    run_scheduled();assert(armed && !failures);

    // Real host reset cancels the retry and still reports restart and sync.
    reset(0x600);
    assert(!is_synced && !armed && !auto_retry_pending && !auto_retry_delay_ms && restarts==1 && bonds_clears==1);
    run_scheduled();assert(!auto_active && !reconnect_count && !failures);
    synced();assert(is_synced && ready==1);
    give_list(true);start_error=0x203;
    resume_radio();assert(last_interval==12 && failures==1 && !reconnect_count && !armed && !auto_active);
}
static void scan_stop_failure_retires_retry(void) {
    int before=failures;
    start_error=525;give_list(true);resume_radio();assert(armed && auto_retry_pending);
    cordial_ble_command stop={.kind=CORDIAL_BLE_SCAN};
    stop_error=1;set_scan(&stop);stop_error=0;
    assert(failures==before+1 && !armed && !auto_retry_pending && !reconnect_count && !scan_id);
}
static void mixed_reconnect_and_create_fallback(void) {
    start_error=direct_error=0;failures=bonds_clears=0;
    const cordial_ble_target targets[]={{{{1},0},true},{{{2},0},false}};
    cordial_ble_command cmd={.kind=CORDIAL_BLE_RECONNECT,.length=sizeof(targets)};
    memcpy(cmd.data,targets,sizeof targets);set_reconnect(&cmd);
    assert(reconnect_fast[0] && !reconnect_fast[1]);
    assert(fast_reconnect_peer(&reconnect_peers[0]) && !fast_reconnect_peer(&reconnect_peers[1]));
    resume_radio();assert(auto_active && last_interval==6);
    struct ble_gap_event event={.connect={.status=525}};
    auto_gap(&event,(void *)(uintptr_t)auto_attempt);assert_backoff(250);
    expire_retry();assert(auto_active && last_interval==12);
    auto_gap(&event,(void *)(uintptr_t)auto_attempt);assert_backoff(500);
    expire_retry();assert(auto_active && last_interval==24);
    event.connect.status=0;event.connect.conn_handle=42;
    auto_gap(&event,(void *)(uintptr_t)auto_attempt);
    assert(!incoming.fast && !auto_retry_interval && !auto_retry_delay_ms);
    incoming.attempt=0;incoming.handle=BLE_HS_CONN_HANDLE_NONE;
    give_list(false);
    links[0]=(link){.token=7,.connection=BLE_HS_CONN_HANDLE_NONE,.fast=true};
    direct_error=525;
    resume_radio();assert(manual && last_interval==6 && !links[0].started);
    direct_error=0;
    run_scheduled();assert(last_interval==12 && links[0].started);
    event.connect.status=525;gap(&event,(void *)(uintptr_t)7);
    run_scheduled();assert(last_interval==24 && links[0].started);
    int before=connects;
    unsigned lost=disconnects;
    gap(&event,(void *)(uintptr_t)7);
    assert(disconnects==lost+1 && last_disconnect.token==7 && last_disconnect.code==CORDIAL_BLE_CONNECTION);
    run_scheduled();assert(connects==before && !links[0].token);
}
static void accept_list_uses_fastest_entitlement_with_existing_links(void) {
    links[0]=(link){.token=20,.connection=10,.interval=12};
    resident_intervals[10]=12;
    give_targets(true,true,false);
    resume_radio();assert(auto_active && last_interval==6);
    auto_active=false;
    give_targets(true,true,true);
    resume_radio();assert(auto_active && last_interval==6);
    auto_active=false;
    // The budget leaves 30 ms for the mouse if the second keyboard takes 7.5 ms.
    links[1]=(link){.token=21,.connection=11,.interval=6};
    resident_intervals[11]=6;
    resume_radio();assert(auto_active && last_interval==24);
    auto_active=false;give_list(false);
    memset(links,0,sizeof links);memset(resident_intervals,0,sizeof resident_intervals);
}
static void fallback_does_not_outlive_radio_load_or_list(void) {
    for(unsigned change=0;change<3;change++) {
        give_list(true);
        if(change!=0) {
            links[0]=(link){.token=20,.connection=10,.interval=12};
            resident_intervals[10]=12;
        }
        start_error=525;resume_radio();assert_backoff(250);
        assert(auto_retry_interval==24);
        start_error=0;
        if(change==0) {
            unsigned deadline=expiry;
            give_targets(true,true,true);
            assert(armed && expiry==deadline && !auto_retry_interval);
            expire_retry();assert(auto_active && last_interval==6);
        } else {
            if(change==1) {
                resident_intervals[10]=24;
                interval_updated(10,0);
            } else {
                resident_intervals[10]=0;
                struct ble_gap_event event={.type=BLE_GAP_EVENT_DISCONNECT,.disconnect={.conn={.conn_handle=10}}};
                gap(&event,NULL);
            }
            assert(!armed && !auto_retry_interval);
            run_scheduled();assert(auto_active && last_interval==12);
        }
        assert(auto_retry_delay_ms==250);
        auto_active=false;
        give_list(false);
    }
}
static void sole_link_lengthens_before_next_create(void) {
    link *l=&links[0];
    *l=(link){.token=20,.connection=10,.create_interval=6,.interval=6};
    resident_intervals[10]=6;
    struct ble_gap_conn_desc desc={.conn_itvl=6,.conn_latency=3,.supervision_timeout=300};
    links[1]=(link){.token=21,.connection=11,.fast=true};resident_intervals[11]=12;
    settle_interval(l,&desc);assert(!updates && !l->settling);
    links[1]=(link){0};resident_intervals[11]=0;
    l->fast=true;settle_interval(l,&desc);assert(!updates && !l->settling);
    l->fast=false;
    update_error=1;settle_interval(l,&desc);
    assert(updates==1 && !l->settling && !lengthening_armed);
    update_error=0;settle_interval(l,&desc);
    assert(updates==2 && l->settling==SETTLE_SUBMITTED && lengthening_armed);
    links[1]=(link){.token=7,.connection=BLE_HS_CONN_HANDLE_NONE,.fast=true};
    int before=connects;
    resume_radio();assert(connects==before && !links[1].started);
    resident_intervals[10]=12;
    interval_updated(10,0);
    run_scheduled();assert(connects==before+1 && !l->settling && !lengthening_armed && l->interval==12 && last_interval==6);
    links[1]=(link){0};
}
static void lengthening_waits_for_early_request_but_releases_on_deadline(void) {
    link *l=&links[0];
    resident_intervals[10]=l->interval=6;
    struct ble_gap_conn_desc desc;
    assert(!ble_gap_conn_find(10,&desc));
    update_error=BLE_HS_EALREADY;
    int before=updates;
    settle_interval(l,&desc);
    assert(updates==before+1 && l->settling==SETTLE_WAIT_PEER && lengthening_armed);
    uint32_t deadline=lengthening_expiry;
    int starts=connects;
    give_list(true);
    resume_radio();assert(connects==starts && !auto_active);
    update_error=0;
    interval_updated(10,0);
    run_scheduled();
    assert(updates==before+2 && l->settling==SETTLE_SUBMITTED && lengthening_expiry==deadline);
    for(unsigned type=BLE_GAP_EVENT_CONN_UPDATE_REQ;type<=BLE_GAP_EVENT_L2CAP_UPDATE_REQ;type++) {
        struct ble_gap_upd_params params={.itvl_min=6,.itvl_max=12},reply=params;
        struct ble_gap_event event={.type=type,.conn_update_req={
            .conn_handle=10,.peer_params=&params,.self_params=type==BLE_GAP_EVENT_CONN_UPDATE_REQ ? &reply:NULL,
        }};
        assert(gap(&event,NULL)==BLE_ERR_CONN_PARMS);
        assert(params.itvl_min==6 && params.itvl_max==12 && reply.itvl_min==6 && reply.itvl_max==12);
    }
    now=deadline-1;lengthening_expired(NULL);
    assert(l->settling==SETTLE_SUBMITTED && !scheduled);
    now=deadline;lengthening_expired(NULL);
    assert(!l->settling && !lengthening_armed);
    run_scheduled();assert(connects==starts+1 && auto_active);
    resident_intervals[10]=12;
    interval_updated(10,0);
    assert(!l->settling && l->interval==12 && updates==before+2);
    auto_active=false;give_list(false);
}
static void peer_timing_requests(void) {
    links[0].fast=true;
    links[1]=(link){.token=21,.connection=11,.fast=true};resident_intervals[11]=6;
    links[2]=(link){.token=22,.connection=12};resident_intervals[12]=24;
    for(unsigned type=BLE_GAP_EVENT_CONN_UPDATE_REQ;type<=BLE_GAP_EVENT_L2CAP_UPDATE_REQ;type++) {
        const struct {uint16_t current,min,max,chosen;} cases[]={
            {12, 6,24,12},
            {24, 6,23,12},
            {12, 6, 6, 0},
            {12,14,22, 0},
            { 6, 8,32,12},
            {12,19,35,24},
        };
        for(unsigned i=0;i<sizeof cases/sizeof *cases;i++) {
            struct ble_gap_upd_params requested={
                .itvl_min=cases[i].min,.itvl_max=cases[i].max,.latency=3,.supervision_timeout=300,
            };
            struct ble_gap_upd_params reply=requested;
            bool ll=type==BLE_GAP_EVENT_CONN_UPDATE_REQ;
            struct ble_gap_event event={.type=type,.conn_update_req={
                .conn_handle=10,.peer_params=&requested,.self_params=ll ? &reply:NULL,
            }};
            resident_intervals[10]=cases[i].current;
            assert(gap(&event,(void *)(uintptr_t)20)==(cases[i].chosen ? 0:BLE_ERR_CONN_PARMS));
            struct ble_gap_upd_params applied=ll ? reply:requested;
            if(ll)assert(requested.itvl_min==cases[i].min && requested.itvl_max==cases[i].max);
            assert(applied.itvl_min==(cases[i].chosen ? cases[i].chosen:cases[i].min));
            assert(applied.itvl_max==(cases[i].chosen ? cases[i].chosen:cases[i].max));
            assert(applied.latency==3 && applied.supervision_timeout==300);
        }
    }
    interval_load load=connection_load(10);
    assert(load.live==2 && load.used==5);
    load=(interval_load){0};
    add_interval(&load,12,true);
    assert(requested_interval(load,24,6,6)==6);
    add_interval(&load,24,false);
    assert(requested_interval(load,24,6,6)==0);
    load=(interval_load){0};
    add_interval(&load,6,true);add_interval(&load,12,true);
    assert(requested_interval(load,24,10,16)==0); // Keep a slot for the fourth peer.
    assert(requested_interval(load,6,8,24)==24); // The closest candidate does not fit.
    assert(requested_interval(load,12,8,24)==12); // Pin even when the budget tightens.

    // NimBLE counts the middle ACL before Cordial receives CONNECT.
    links[2]=(link){0};resident_intervals[12]=0;
    resident_intervals[10]=24;resident_intervals[13]=12;
    struct ble_gap_upd_params params={.itvl_min=8,.itvl_max=12};
    struct ble_gap_event event={.type=BLE_GAP_EVENT_L2CAP_UPDATE_REQ,.conn_update_req={
        .conn_handle=10,.peer_params=&params,
    }};
    assert(!by_handle(13) && gap(&event,NULL)==BLE_ERR_CONN_PARMS);
    assert(params.itvl_min==8 && params.itvl_max==12);
    resident_intervals[13]=0;
    assert(!gap(&event,NULL) && params.itvl_min==12 && params.itvl_max==12);

    // Without a connection descriptor, there is no current interval to negotiate from.
    event.conn_update_req.conn_handle=13;
    params.itvl_min=8;
    assert(gap(&event,NULL)==BLE_ERR_CONN_PARMS && params.itvl_min==8 && params.itvl_max==12);
}
int main(void) {
    serializes_operations();
    retry_preserves_residents();
    cordial_ble_command c={.kind=CORDIAL_BLE_RECONNECT,
        .length=(MYNEWT_VAL(BLE_STORE_MAX_BONDS)-1)*sizeof(cordial_ble_target)};
    set_reconnect(&c);
    assert(reconnect_count==MYNEWT_VAL(BLE_STORE_MAX_BONDS)-1 && failures==1);
    c.length+=sizeof(cordial_ble_target);
    set_reconnect(&c);
    assert(reconnect_count==MYNEWT_VAL(BLE_STORE_MAX_BONDS)-1 && failures==2);
    scan_stop_failure_retires_retry();
    mixed_reconnect_and_create_fallback();
    accept_list_uses_fastest_entitlement_with_existing_links();
    fallback_does_not_outlive_radio_load_or_list();
    sole_link_lengthens_before_next_create();
    lengthening_waits_for_early_request_but_releases_on_deadline();
    peer_timing_requests();
    lost_auto_reattempt_defers_retry();
    reattempt_ends_pending_cancel();
    lost_direct_create_restarts();
}
''')

    def test_btstack_resolves_private_advertisers_before_offering_admission(self):
        source = (ROOT / "adapters/btstack/c/profiles.c").read_text()
        helper = source[source.index("static void offer_incoming("):source.index("int cordial_profiles_bonds(")]
        run_c(r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
typedef int irk_lookup_state_t;
enum {IRK_LOOKUP_SUCCEEDED=1,IRK_LOOKUP_FAILED=2,CORDIAL_INCOMING=4};
typedef struct {uint8_t address[6],random,transport;} cordial_peer;
typedef struct {int kind;uint32_t number;cordial_peer peer;} cordial_event;
static struct {uint32_t attempt;uint16_t handle;cordial_peer peer;bool closing,offered;} incoming[4];
static int state,offers,rejects;
static bool accept=true;
static cordial_event last;
static int sm_identity_resolving_state(uint16_t h){assert(h==42);return state;}
static int sm_le_device_index(uint16_t h){assert(h==42);return 3;}
static bool le_identity(int index,cordial_peer *p){assert(index==3);*p=(cordial_peer){.address={1,2,3,4,5,6},.transport=1};return true;}
static void reject_incoming(unsigned i){assert(i==0);incoming[i].closing=true;rejects++;}
static int cordial_emit_event(void *l,cordial_event event){assert(!l);last=event;offers++;return accept;}
''' + helper + r'''
int main(void){
    incoming[0].attempt=1;incoming[0].handle=42;
    incoming[0].peer=(cordial_peer){.random=1,.transport=1,.address={0x45,1,2,3,4,5}};
    offer_incoming(0);assert(!offers && !rejects); // SM still resolving RPA.
    state=IRK_LOOKUP_SUCCEEDED;offer_incoming(0);
    assert(offers==1 && last.peer.address[0]==1 && !last.peer.random && last.number==1);
    offer_incoming(0);assert(offers==1);
    incoming[0].offered=false;accept=false;offer_incoming(0);assert(rejects==1 && incoming[0].closing);
    incoming[0].closing=incoming[0].offered=false;incoming[0].peer.random=1;incoming[0].peer.address[0]=0x45;
    state=IRK_LOOKUP_FAILED;offer_incoming(0);assert(rejects==2 && offers==2);
}
''')

    def test_btstack_admission_recovers_encryption_completed_before_admission(self):
        source = (ROOT / "adapters/btstack/c/profiles.c").read_text()
        start = source.index("static void security_ready(")
        helper = source[start:source.index("\n}", start) + 2]
        run_c(r'''
#include <assert.h>
#include <stdbool.h>
#include <stddef.h>
typedef int irk_lookup_state_t;
enum {IRK_LOOKUP_SUCCEEDED=1,IRK_LOOKUP_FAILED=2,CORDIAL_AUTHENTICATION=3};
enum {SM_INITIATOR_PH4_HAS_LTK,SM_INITIATOR_CONNECTED};
typedef struct {int sm_engine_state;} sm_connection_t;
typedef struct {sm_connection_t sm_connection;} hci_connection_t;
typedef struct {bool closing,security_requested,pairing,adopted,authenticated;int handle;} cordial_connection;
typedef struct {int unused;} cordial_peer;
static int state=IRK_LOOKUP_SUCCEEDED,key_size=16,started,failed;
static bool bonded=true,waiting;
static bool security_wait_for(int h){(void)h;return waiting;}
static irk_lookup_state_t sm_identity_resolving_state(int h){(void)h;return state;}
static void cordial_fail(cordial_connection *l,int error){(void)l;assert(error==CORDIAL_AUTHENTICATION);failed++;}
static int gap_encryption_key_size(int h){(void)h;return key_size;}
static bool gap_bonded(int h){(void)h;return bonded;}
static void cordial_begin_profile(cordial_connection *l){assert(l->authenticated);started++;}
static int sm_le_device_index(int h){return h;}
static bool le_identity(int i,cordial_peer *p){(void)i;(void)p;return false;}
static bool has_key(cordial_peer p){(void)p;return false;}
static void le_device_db_remove(int i){(void)i;assert(false);}
static hci_connection_t *hci_connection_for_handle(int h){(void)h;assert(false);return NULL;}
static void sm_request_pairing(int h){(void)h;assert(false);}
''' + helper + r'''
int main(void){
    cordial_connection l={.handle=42};
    security_ready(&l);assert(l.authenticated && started==1 && !failed);
    l.authenticated=false;key_size=0;security_ready(&l);assert(!l.authenticated && started==1);
    key_size=16;waiting=true;security_ready(&l);assert(!l.authenticated && started==1);
    waiting=false;bonded=false;security_ready(&l);assert(!l.authenticated && started==1);
    bonded=true;l.pairing=true;l.adopted=true;
    security_ready(&l);assert(l.authenticated && started==2 && !failed);
    l.authenticated=false;state=IRK_LOOKUP_FAILED;security_ready(&l);assert(failed==1 && !l.authenticated);
}
''')

    def test_portable_peer_only_bonds_inventory_conversion_and_deletion(self):
        source = (ROOT / "platforms/esp32s3/components/platform/bonds.c").read_text()
        source = "\n".join(line for line in source.splitlines() if not line.startswith("#include"))
        native=(ROOT / "platforms/esp32s3/components/platform/nimble.c").read_text()
        imports=native[native.index("    if(c->kind==CORDIAL_BLE_IMPORT"):native.index("    if (c->kind==CORDIAL_BLE_CONNECT)")]
        errors=native[native.index("static uint8_t bond_error("):native.index("static void complete(")]
        unpair=native[native.index("static int unpair_view("):native.index("static int start_scan(")]
        inventory=native[native.index("static bool bonds("):native.index("static uint8_t security_error(")]
        cancel=native[native.index("static int cancel_auto(void) {"):native.index("static void clear_auto_retry(")]
        resume=native[native.index("static void resume_radio(void) {"):native.index("static void security_ready(")]
        process=native[native.index("static bool changes_privacy("):native.index("static void synced(")]
        run_c(r'''
#include <assert.h>
#include <stdbool.h>
#include "ble.h"
#include <stdint.h>
#include <string.h>
#define pdTRUE 1
#define BLE_HS_CONN_HANDLE_NONE 65535
#define BLE_OWN_ADDR_PUBLIC 0
#define BLE_HS_FOREVER (-1)
enum { BLE_HS_EINVAL=1, BLE_HS_ENOMEM=2, BLE_HS_ENOENT=3, BLE_HS_EBUSY=4, BLE_HS_ESTORE_FAIL=5,
    BLE_HS_EBADDATA=6, BLE_HS_ETIMEOUT=7, BLE_HS_ETIMEOUT_HCI=8, BLE_HS_EALREADY=9, BLE_HS_EPREEMPTED=10,
    BLE_ERR_MEM_CAPACITY=7, BLE_ERR_CMD_DISALLOWED=12, BLE_ERR_CONN_SPVN_TMO=8, BLE_ERR_UNK_CONN_ID=2,
    BLE_STORE_OBJ_TYPE_OUR_SEC=1, BLE_STORE_OBJ_TYPE_PEER_SEC=2 };
#define BLE_HS_HCI_ERR(x) (0x200+(x))
typedef struct { uint8_t type, val[6]; } ble_addr_t;
static const ble_addr_t any={.type=255};
#define BLE_ADDR_ANY (&any)
static int ble_addr_cmp(const ble_addr_t *a,const ble_addr_t *b) {return memcmp(a,b,sizeof(*a));}
struct ble_store_key_sec {ble_addr_t peer_addr;uint8_t idx;};
struct ble_store_value_sec {ble_addr_t peer_addr;uint8_t key_size;uint16_t ediv;uint64_t rand_num;
    uint8_t ltk[16],ltk_present,irk[16],irk_present,csrk[16],csrk_present;uint32_t sign_counter;unsigned authenticated,sc;};
union ble_store_key {struct ble_store_key_sec sec;};
union ble_store_value {struct ble_store_value_sec sec;};
static int ble_store_config_read(int t,const union ble_store_key *k,union ble_store_value *v) {(void)t;(void)k;(void)v;return BLE_HS_ENOENT;}
static int ble_store_config_write(int t,const union ble_store_value *v) {(void)t;(void)v;return 0;}
static int ble_store_config_delete(int t,const union ble_store_key *k) {(void)t;(void)k;return BLE_HS_ENOENT;}
''' + source + r'''
int cordial_ble_resolve_key(const uint8_t *irk,const uint8_t *rpa) { return irk[0]==28 && rpa[5]==0x40; }
static int live, removes, adds, scans, write_error, cleanup_error, restart_error, stop_error, removal_error;
static int privacy_removes, radio_failures, results, inventories;
static cordial_ble_event last;
struct ble_gap_conn_desc { int unused; };
struct ble_npl_event {int unused;};
enum { SETTLE_RETRY=2 };
typedef struct {uint32_t token;uint16_t connection,create_interval;cordial_ble_peer peer;uint8_t settling;bool started,pairing,fast;} link;
static link links[MYNEWT_VAL(BLE_MAX_CONNECTIONS)];
static bool is_synced=true,auto_active,auto_cancel,auto_dirty,auto_consumed,scanning;
static unsigned reconnect_count;
static ble_addr_t reconnect_peers[MYNEWT_VAL(BLE_STORE_MAX_BONDS)-1];
static bool reconnect_fast[MYNEWT_VAL(BLE_STORE_MAX_BONDS)-1];
static uint64_t scan_id=1;
static uint32_t auto_attempt;
static uint16_t auto_interval,auto_retry_interval;
static struct {uint16_t handle;} incoming={.handle=BLE_HS_CONN_HANDLE_NONE};
static int commands;
struct ble_gap_conn_params {int unused;};
typedef struct {unsigned live,used;} interval_load;
static interval_load connection_load(uint16_t handle) {(void)handle;assert(false);return (interval_load){0};}
static bool lengthening_due(void) {assert(false);return false;}
static int ble_gap_conn_find(uint16_t handle,struct ble_gap_conn_desc *d) {(void)handle;(void)d;assert(false);return 1;}
static void settle_interval(link *l,const struct ble_gap_conn_desc *d) {(void)l;(void)d;assert(false);}
static void finish_lengthening(link *l) {(void)l;assert(false);}
static uint16_t entitlement(interval_load load,bool fast) {(void)load;(void)fast;assert(false);return 0;}
#define INTERVAL_FAST 6
#define INTERVAL_MEDIUM 12
static struct ble_gap_conn_params connection_params(uint16_t interval) {(void)interval;assert(false);return (struct ble_gap_conn_params){0};}
static bool auto_retry_pending;
static bool defer_auto(int status) {(void)status;assert(false);return false;}
static bool retry_direct(link *l,int status) {(void)l;(void)status;assert(false);return false;}
static cordial_ble_command queue[2];static unsigned queued;
static int xQueuePeek(int q,cordial_ble_command *c,int wait) {
    (void)q;(void)wait;if(!queued)return 0;*c=queue[0];return pdTRUE;
}
static int xQueueReceive(int q,cordial_ble_command *c,int wait) {
    if(!xQueuePeek(q,c,wait))return 0;
    memmove(queue,queue+1,--queued*sizeof(*queue));return pdTRUE;
}
static int ble_gap_conn_find_by_addr(const ble_addr_t *p, struct ble_gap_conn_desc *d) {(void)p;(void)d;return live?0:BLE_HS_ENOENT;}
static int stop_scan(void) {scans++;scanning=false;return stop_error;}
static int start_scan(void) {
    assert(!queued && !auto_active);
    if(!scan_id || scanning)return 0;
    scans++;scanning=!restart_error;return restart_error;
}
static int ble_gap_conn_cancel(void) {assert(false);return 0;}
static int ble_gap_conn_active(void) {return 0;}
static void recover_create(void) {assert(!auto_active);}
static int ble_gap_wl_set(const ble_addr_t *p,unsigned count) {(void)p;(void)count;assert(false);return 0;}
static int gap(void *event,void *arg) {(void)event;(void)arg;return 0;}
static int auto_gap(void *event,void *arg) {(void)event;(void)arg;return 0;}
static int ble_gap_connect(int own,const ble_addr_t *p,int timeout,const struct ble_gap_conn_params *params,int (*cb)(void *,void *),void *arg) {
    (void)own;(void)p;(void)timeout;(void)params;(void)cb;(void)arg;assert(false);return 0;
}
static void fail(link *l,uint8_t code) {(void)l;(void)code;assert(false);}
static void schedule_radio(void) {assert(false);}
static int ble_hs_pvcy_remove_entry(uint8_t type,const uint8_t *addr) {
    (void)type;(void)addr;assert(!live);privacy_removes++;
    if(removal_error)return removal_error;
    if(write_error && adds)return cleanup_error;
    return 0;
}
static int ble_store_util_delete_peer(const ble_addr_t *p) {
    removes++;
    union ble_store_key k={.sec={.peer_addr=*p}};
    while(!cordial_bonds_delete(BLE_STORE_OBJ_TYPE_OUR_SEC,&k)) {}
    while(!cordial_bonds_delete(BLE_STORE_OBJ_TYPE_PEER_SEC,&k)) {}
    return 0;
}
''' + unpair + r'''
static int ble_store_write_peer_sec(const struct ble_store_value_sec *v) {
    union ble_store_value value={.sec=*v};adds++;if(write_error)return write_error;return cordial_bonds_write(BLE_STORE_OBJ_TYPE_PEER_SEC,&value);
}
static ble_addr_t address(cordial_ble_peer p) {ble_addr_t a={.type=p.random};for(unsigned i=0;i<6;i++)a.val[i]=p.address[5-i];return a;}
static cordial_ble_peer peer(ble_addr_t p) {cordial_ble_peer a={.random=p.type};for(unsigned i=0;i<6;i++)a.address[i]=p.val[5-i];return a;}
static void emit(const cordial_ble_event *e) {
    if(e->kind==CORDIAL_BLE_FAILED) {assert(e->code==CORDIAL_BLE_RADIO && !e->request);radio_failures++;return;}
    if(e->kind==CORDIAL_BLE_BONDS) {inventories++;return;}
    assert(e->kind==CORDIAL_BLE_BOND_RESULT || e->kind==CORDIAL_BLE_FORGOTTEN);
    last=*e;results++;
}
static void radio_failed(void) {
    cordial_ble_event e={.kind=CORDIAL_BLE_FAILED,.code=CORDIAL_BLE_RADIO};emit(&e);
    scan_id=0;reconnect_count=0;
}
''' + errors + inventory + cancel + resume + r'''
static void command(const cordial_ble_command *c) {int status=0;
''' + imports + r'''
}
''' + process + r'''
static void run_command(const cordial_ble_command *c) {
    assert(!queued);queue[0]=*c;queued=1;int before=results;
    process_commands(NULL);
    assert(!queued && results==before+1 && last.request==c->request);
    assert(last.kind==(c->kind==CORDIAL_BLE_FORGET ? CORDIAL_BLE_FORGOTTEN:CORDIAL_BLE_BOND_RESULT));
}
int main(void) {
    uint8_t r[145]={0},out[145];r[0]=77;r[8]=2;r[9]=1;r[16]=1;
    for(int j=0;j<6;j++)r[10+j]=0xc0+j;
    uint8_t *p=r+81;p[0]=47;p[1]=16;p[2]=0x34;p[3]=0x12;
    for(int j=4;j<64;j++)p[j]=j;
    assert(!cordial_bonds_same_privacy(r,145));
    assert(!cordial_bonds_import(r,145));
    assert(cordial_bonds_same_privacy(r,145));
    r[0]++; assert(cordial_bonds_same_privacy(r,145)); r[0]--;
    r[109]++; assert(!cordial_bonds_same_privacy(r,145)); r[109]--;
    uint8_t raw[6]={0,0,0,0,0,0x40},resolved[6],type;
    assert(cordial_bonds_resolve_rpa(raw,resolved,&type) && type==1 && resolved[0]==0xc5);
    ble_addr_t peers[MYNEWT_VAL(BLE_STORE_MAX_BONDS)];int count;
    assert(!cordial_bonds_peers(peers,&count,MYNEWT_VAL(BLE_STORE_MAX_BONDS)) && count==1);
    assert(peers[0].type==1 && peers[0].val[0]==0xc5);
    union ble_store_key k={.sec={.peer_addr=peers[0]}};union ble_store_value v;
    assert(cordial_bonds_read(BLE_STORE_OBJ_TYPE_OUR_SEC,&k,&v)==BLE_HS_ENOENT);
    assert(!cordial_bonds_read(BLE_STORE_OBJ_TYPE_PEER_SEC,&k,&v));
    assert(v.sec.ediv==0x1234 && v.sec.rand_num==UINT64_C(0x0405060708090a0b));
    assert(v.sec.ltk[0]==27 && v.sec.irk[0]==43 && v.sec.csrk[0]==59);
    assert(!cordial_bonds_write(BLE_STORE_OBJ_TYPE_PEER_SEC,&v));
    assert(!cordial_bonds_export(&peers[0],out) && !memcmp(r,out,145));
    assert(cordial_bonds_delete(BLE_STORE_OBJ_TYPE_OUR_SEC,&k)==BLE_HS_ENOENT);
    assert(!cordial_bonds_mark_dirty(&peers[0]));
    assert(!cordial_bonds_delete(BLE_STORE_OBJ_TYPE_PEER_SEC,&k));
    assert(cordial_bonds_dirty(&peers[0]));
    assert(cordial_bonds_delete(BLE_STORE_OBJ_TYPE_PEER_SEC,&k)==BLE_HS_ENOENT);
    assert(!cordial_bonds_peers(peers,&count,MYNEWT_VAL(BLE_STORE_MAX_BONDS)) && count==0);
    assert(cordial_bonds_read(BLE_STORE_OBJ_TYPE_PEER_SEC,&k,&v)==BLE_HS_ENOENT);
    cordial_bonds_clean(&k.sec.peer_addr);assert(!cordial_bonds_dirty(&k.sec.peer_addr));
    // A real two-direction record must terminate each delete-all loop.
    memcpy(r+17,r+81,64);assert(!cordial_bonds_import(r,145));
    assert(!cordial_bonds_delete(BLE_STORE_OBJ_TYPE_OUR_SEC,&k));
    assert(cordial_bonds_delete(BLE_STORE_OBJ_TYPE_OUR_SEC,&k)==BLE_HS_ENOENT);
    assert(!cordial_bonds_delete(BLE_STORE_OBJ_TYPE_PEER_SEC,&k));
    for(int i=0;i<MYNEWT_VAL(BLE_STORE_MAX_BONDS);i++) {r[15]=i;assert(!cordial_bonds_import(r,145));}
    r[15]=MYNEWT_VAL(BLE_STORE_MAX_BONDS);assert(cordial_bonds_import(r,145)==BLE_HS_ENOMEM);
    assert(!cordial_bonds_peers(peers,&count,MYNEWT_VAL(BLE_STORE_MAX_BONDS)) && count==MYNEWT_VAL(BLE_STORE_MAX_BONDS));
    cordial_bonds_clear();assert(!cordial_bonds_peers(peers,&count,MYNEWT_VAL(BLE_STORE_MAX_BONDS)) && count==0);
    assert(!cordial_bonds_same_privacy(r,145));
    cordial_ble_command c={.kind=CORDIAL_BLE_IMPORT,.length=145,.request=42};memcpy(c.data,r,145);
    run_command(&c);assert(!last.code && removes==1 && adds==1 && scans==2);
    run_command(&c);assert(!last.code && removes==1 && adds==1 && scans==2);
    // Changed privacy cannot tear down an established link.
    live=1;c.data[109]++;run_command(&c);assert(!last.code && removes==1 && adds==1);
    c.data[109]--;
    ble_addr_t addr={.type=r[9]};reverse(addr.val,r+10,6);
    assert(!cordial_bonds_mark_dirty(&addr));
    run_command(&c);assert(!last.code && cordial_bonds_dirty(&addr) && removes==1);
    live=0;run_command(&c);assert(!last.code && !cordial_bonds_dirty(&addr) && removes==2 && adds==2);
    // A native late-identity write can change IRK without a repeat callback.
    k.sec.peer_addr=addr;assert(!cordial_bonds_read(BLE_STORE_OBJ_TYPE_PEER_SEC,&k,&v));
    v.sec.irk[0]++;assert(!cordial_bonds_write(BLE_STORE_OBJ_TYPE_PEER_SEC,&v));
    assert(cordial_bonds_dirty(&addr));
    adds=0;write_error=0x212;cleanup_error=0x20c;restart_error=BLE_HS_ENOMEM;
    int deleted=removes,privacy=privacy_removes,scanned=scans;
    run_command(&c);
    assert(last.code==CORDIAL_BLE_RADIO && adds==1);
    assert(removes==deleted+1 && privacy_removes==privacy+2 && scans==scanned+2);
    assert(cordial_bonds_dirty(&addr));
    assert(!cordial_bonds_export(&addr,out) && !memcmp(out,c.data,145));
    assert(radio_failures==1 && !scan_id);
    write_error=cleanup_error=restart_error=0;scan_id=2;
    run_command(&c);assert(!last.code && adds==2 && !cordial_bonds_dirty(&addr));
    assert(!cordial_bonds_export(&addr,out) && !memcmp(out,c.data,145));
    // Scan failure before import leaves installed keys untouched and skips cleanup.
    c.data[109]++;stop_error=BLE_HS_EBUSY;restart_error=BLE_HS_ENOMEM;
    int before=removes;privacy=privacy_removes;scanned=scans;
    run_command(&c);assert(last.code==CORDIAL_BLE_BUSY && removes==before && adds==2);
    assert(privacy_removes==privacy && scans==scanned+2);
    assert(!cordial_bonds_export(&addr,out) && out[109]==c.data[109]-1);
    assert(radio_failures==2 && !scan_id);
    stop_error=0;scan_id=3;
    run_command(&c);assert(last.code==CORDIAL_BLE_OK && adds==3 && !cordial_bonds_dirty(&addr));
    assert(!cordial_bonds_export(&addr,out) && !memcmp(out,c.data,145));
    assert(radio_failures==3 && !scan_id);
    scanned=scans;process_commands(NULL);
    assert(scans==scanned && radio_failures==3);
    c.length=144;before=removes;privacy=privacy_removes;
    run_command(&c);assert(last.code==CORDIAL_BLE_STORAGE && removes==before && adds==3);
    assert(privacy_removes==privacy && !cordial_bonds_export(&addr,out) && !memcmp(out,c.data,145));
    // Successful cleanup also preserves the import failure and permits a retry.
    c.length=145;c.data[109]++;write_error=0x212;before=removes;privacy=privacy_removes;
    run_command(&c);assert(last.code==CORDIAL_BLE_RADIO && adds==4);
    assert(removes==before+2 && privacy_removes==privacy+2 && !cordial_bonds_dirty(&addr));
    assert(cordial_bonds_export(&addr,out)==BLE_HS_ENOENT);
    write_error=restart_error=0;scan_id=4;run_command(&c);assert(!last.code && adds==5);
    assert(!cordial_bonds_export(&addr,out) && !memcmp(out,c.data,145));
    // Forget commits its bond result even when the scan restart fails.
    c.kind=CORDIAL_BLE_FORGET;c.peer=peer(addr);restart_error=BLE_HS_ENOMEM;
    run_command(&c);assert(last.code==CORDIAL_BLE_OK && radio_failures==4 && !scan_id);
    assert(cordial_bonds_export(&addr,out)==BLE_HS_ENOENT && !cordial_bonds_dirty(&addr));
    scanned=scans;process_commands(NULL);assert(scans==scanned && radio_failures==4);
    // A failed forget retains its keys and its primary failure independently.
    assert(!cordial_bonds_import(c.data,c.length));
    removal_error=BLE_HS_ETIMEOUT;scan_id=5;
    run_command(&c);assert(last.code==CORDIAL_BLE_TIMEOUT && radio_failures==5 && !scan_id);
    assert(!cordial_bonds_export(&addr,out) && !memcmp(out,c.data,145));
    removal_error=0;scan_id=6;
    run_command(&c);assert(last.code==CORDIAL_BLE_OK && radio_failures==6 && !scan_id);
    assert(cordial_bonds_export(&addr,out)==BLE_HS_ENOENT);
    restart_error=0;
    // A failed removal for an identity without host keys consumes no bond slot.
    cordial_bonds_clear();assert(!cordial_bonds_mark_dirty(&addr));
    removal_error=BLE_HS_HCI_ERR(BLE_ERR_CMD_DISALLOWED);
    assert(unpair_view(&addr)==removal_error && cordial_bonds_dirty(&addr));
    assert(cordial_bonds_export(&addr,out)==BLE_HS_ENOENT);
    assert(!cordial_bonds_peers(peers,&count,MYNEWT_VAL(BLE_STORE_MAX_BONDS)) && count==0);
    for(int i=0;i<MYNEWT_VAL(BLE_STORE_MAX_BONDS);i++) {r[15]=i;assert(!cordial_bonds_import(r,145));}
    // A retry needs no free host slot, even if the controller entry is absent.
    removal_error=BLE_HS_HCI_ERR(BLE_ERR_UNK_CONN_ID);
    assert(!unpair_view(&addr) && !cordial_bonds_dirty(&addr));
    assert(!cordial_bonds_peers(peers,&count,MYNEWT_VAL(BLE_STORE_MAX_BONDS)) && count==MYNEWT_VAL(BLE_STORE_MAX_BONDS));
    assert(cordial_bonds_export(&addr,out)==BLE_HS_ENOENT);
    // A replacement with no IRK retains its exact host keys on removal failure.
    cordial_bonds_clear();r[15]=addr.val[0];r[81]&=~2;
    assert(!cordial_bonds_import(r,145) && !cordial_bonds_mark_dirty(&addr));
    removal_error=BLE_HS_HCI_ERR(BLE_ERR_CMD_DISALLOWED);
    assert(unpair_view(&addr)==removal_error && cordial_bonds_dirty(&addr));
    assert(!cordial_bonds_export(&addr,out) && !memcmp(out,r,145));
    assert(!cordial_bonds_read(BLE_STORE_OBJ_TYPE_PEER_SEC,&k,&v) && !v.sec.irk_present);
    removal_error=0;assert(!unpair_view(&addr) && !cordial_bonds_dirty(&addr));
    assert(cordial_bonds_export(&addr,out)==BLE_HS_ENOENT);
    // A batch finishes both bond operations before its single scan restart.
    c.kind=CORDIAL_BLE_IMPORT;memcpy(c.data,r,145);queue[0]=c;
    queue[1]=(cordial_ble_command){.kind=CORDIAL_BLE_FORGET,.request=43,.peer=peer(addr)};
    queued=2;scan_id=7;restart_error=BLE_HS_ENOMEM;
    before=results;int published=inventories;scanned=scans;
    process_commands(NULL);
    assert(!queued && results==before+2 && inventories==published+2);
    assert(last.kind==CORDIAL_BLE_FORGOTTEN && last.request==43 && last.code==CORDIAL_BLE_OK);
    assert(radio_failures==7 && !scan_id && scans==scanned+3);
    assert(cordial_bonds_export(&addr,out)==BLE_HS_ENOENT);
    process_commands(NULL);assert(radio_failures==7 && scans==scanned+3);
}
''')

    def test_nimble_scan_preserves_private_address_and_restores_resolution(self):
        source = (ROOT / "platforms/esp32s3/components/platform/nimble.c").read_text()
        functions = source[source.index("static int stop_scan("):
                           source.index("static ble_addr_t address(")]
        begin=functions.index("static int unpair_view(")
        end=functions.index("static int start_scan(",begin)
        functions=functions[:begin]+functions[end:]
        bonds = source[source.index("static bool bonds("):source.index("static uint8_t security_error(")]
        report = source[source.index("        struct ble_hs_adv_fields fields;"):
                        source.index("    case BLE_GAP_EVENT_DISC_COMPLETE:")].rsplit("    }", 1)[0]
        run_c(r'''
#include <stdbool.h>
#include <assert.h>
#include <string.h>
#include "ble.h"
enum { BLE_ADDR_PUBLIC, BLE_ADDR_RANDOM, BLE_OWN_ADDR_PUBLIC=0,
    BLE_HS_FOREVER=0, BLE_HS_CONN_HANDLE_NONE=65535,
    BLE_HCI_ADV_RPT_EVTYPE_ADV_IND=0, BLE_HCI_ADV_RPT_EVTYPE_DIR_IND=1 };
typedef struct { uint8_t type, val[6]; } ble_addr_t;
static const ble_addr_t any;
#define BLE_ADDR_ANY (&any)
struct ble_gap_disc_params { int itvl, window, filter_duplicates; };
struct ble_hs_adv_fields { uint8_t *name; uint8_t name_len; uint16_t appearance; bool appearance_is_present; };
static uint16_t appearance;
struct ble_gap_event { struct { ble_addr_t addr; uint8_t *data;
    int length_data, rssi, event_type; } disc; };
static struct { unsigned token, connection; } links[MYNEWT_VAL(BLE_MAX_CONNECTIONS)];
static uint64_t scan_id;
static bool scan_unresolved, active, auto_active, resolution=true;
static unsigned cancels, starts, queries, emitted;
static int scan_error, resolve_error;
static bool resolved;
static ble_addr_t identity;
static cordial_ble_event last;
static ble_addr_t stored[MYNEWT_VAL(BLE_STORE_MAX_BONDS)];
static int count, store_error;
static int cordial_bonds_peers(ble_addr_t *out,int *n,int capacity) {
    assert(capacity==MYNEWT_VAL(BLE_STORE_MAX_BONDS));memcpy(out,stored,sizeof stored);*n=count;return store_error;
}
static void emit(const cordial_ble_event *e) { last=*e;emitted++; }
static int ble_gap_disc_active(void) { return active; }
static int ble_gap_disc_cancel(void) { cancels++;active=false;return 0; }
static int ble_hs_pvcy_set_resolve_enabled(int enabled) {
    assert(!active);if(resolve_error) return resolve_error;
    resolution=enabled;return 0;
}
static int gap(struct ble_gap_event *e,void *arg);
static int ble_gap_disc(int own,int duration,struct ble_gap_disc_params *params,
    int (*cb)(struct ble_gap_event *,void *),void *arg) {
    (void)own;(void)duration;(void)params;(void)cb;(void)arg;
    assert(!resolution);starts++;active=!scan_error;return scan_error;
}
static bool cordial_bonds_resolve_rpa(const uint8_t *raw,uint8_t *out,uint8_t *type) {
    assert(raw[5]==0x45);queries++;memcpy(out,identity.val,6);*type=identity.type;return resolved;
}
static int ble_hs_adv_parse_fields(struct ble_hs_adv_fields *f,const void *data,int len) {
    (void)data;(void)len;memset(f,0,sizeof *f);f->appearance=appearance;f->appearance_is_present=appearance!=0;return 0;
}
''' + functions + bonds + r'''
static int gap(struct ble_gap_event *event,void *arg) {
    (void)arg;
''' + report + r'''
}
int main(void) {
    assert(!start_scan() && !starts && resolution);
    scan_id=1;assert(!start_scan() && active && scan_unresolved && !resolution);
    struct ble_gap_event e={.disc={.addr={.type=1,.val={1,2,3,4,5,0x45}}}};
    identity=(ble_addr_t){.type=0,.val={9,8,7,6,5,4}};resolved=true;
    appearance=0x03c1;gap(&e,NULL);assert(emitted==1 && queries==1 && last.number==0x03c1);
    appearance=0;gap(&e,NULL);assert(last.number==0);
    assert(last.peer.address[0]==4 && !last.peer.random);
    assert(last.address.address[0]==0x45 && last.address.random);
    assert(last.scan==1 && last.code);
    resolved=false;gap(&e,NULL);assert(last.peer.address[0]==0x45);
    resolved=true;memset(&identity,0,sizeof identity);gap(&e,NULL);
    assert(last.peer.address[0]==0x45); // A local-IRK match is not a peer identity.
    e.disc.addr.type=2;gap(&e,NULL);assert(emitted==4); // Never copy an identity as raw.
    assert(!stop_scan() && !active && resolution && !scan_unresolved && cancels==1);
    e.disc.addr.type=1;gap(&e,NULL);assert(emitted==4);
    links[0].token=1;links[0].connection=BLE_HS_CONN_HANDLE_NONE;
    assert(!start_scan() && starts==1 && resolution); // No toggle during initiation.
    links[0].connection=1;assert(!start_scan() && starts==2 && active);
    assert(!stop_scan() && resolution);
    scan_error=5;assert(start_scan()==5 && !scan_unresolved && resolution);
    scan_error=0;resolve_error=6;assert(start_scan()==6 && !scan_unresolved && resolution);
    // A successful native unpair return cannot hide keys that remain stored.
    stored[0]=e.disc.addr;count=1;
    assert(bonds(NULL) && !bonds(&e.disc.addr));
    count=0;assert(bonds(&e.disc.addr));
    store_error=1;assert(!bonds(&e.disc.addr));
    return 0;
}
''')





    def test_adopted_reserve_rejects_repeat_pairing_without_deleting_bond(self):
        source = (ROOT / "platforms/esp32s3/components/platform/nimble.c").read_text()
        repeat = source[source.index("    case BLE_GAP_EVENT_REPEAT_PAIRING: {"):
                        source.index("    case BLE_GAP_EVENT_NOTIFY_RX: {")]
        repeat = repeat[repeat.index("{")+1:repeat.rindex("}")]
        run_c(r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include "ble.h"
enum {BLE_GAP_REPEAT_PAIRING_IGNORE, BLE_GAP_REPEAT_PAIRING_RETRY};
typedef struct {bool pairing,adopted,closing;uint16_t connection;} link;
static link current={.pairing=true,.connection=1};
struct ble_gap_conn_desc {int peer_id_addr;};
struct ble_store_key_sec {int peer_addr;};
struct ble_store_value_sec {bool irk_present;};
struct ble_gap_event {struct {uint16_t conn_handle;} repeat_pairing;};
static unsigned failures,deletes;
static link *by_handle(uint16_t handle) {assert(handle==1);return &current;}
static void fail(link *l,int code) {assert(l==&current && code==CORDIAL_BLE_AUTH);failures++;l->closing=true;}
static int ble_gap_conn_find(uint16_t handle,struct ble_gap_conn_desc *desc) {assert(handle==1);desc->peer_id_addr=2;return 0;}
static int ble_store_read_peer_sec(const struct ble_store_key_sec *key,struct ble_store_value_sec *value) {assert(key->peer_addr==2);value->irk_present=true;return 0;}
static int cordial_bonds_mark_dirty(const int *peer) {assert(*peer==2);return 0;}
static int ble_store_util_delete_peer(const int *peer) {assert(*peer==2);deletes++;return 0;}
static int repeat_pairing(struct ble_gap_event *event) {link *l;
''' + repeat + r'''
}
int main(void) {
    struct ble_gap_event event={.repeat_pairing={.conn_handle=1}};
    assert(repeat_pairing(&event)==BLE_GAP_REPEAT_PAIRING_RETRY && deletes==1 && !failures);
    current.adopted=true;
    assert(repeat_pairing(&event)==BLE_GAP_REPEAT_PAIRING_IGNORE && deletes==1 && failures==1);
    assert(current.pairing && current.closing);
    assert(repeat_pairing(&event)==BLE_GAP_REPEAT_PAIRING_IGNORE && deletes==1 && failures==1);
}
''')

    def test_native_authentication_failure_keeps_link_insecure(self):
        source = (ROOT / "platforms/esp32s3/components/platform/nimble.c").read_text()
        classify = source[source.index("static uint8_t security_error("):source.index("static void fail(")]
        encryption = source[source.index("    case BLE_GAP_EVENT_ENC_CHANGE: {"):source.index("    case BLE_GAP_EVENT_PASSKEY_ACTION: {")]
        encryption = encryption[encryption.index("{")+1:encryption.rindex("}")]
        run_c(NIMBLE_SECURITY + classify + r'''
struct ble_gap_conn_desc { struct {bool encrypted,bonded;} sec_state; };
struct ble_gap_event {struct {uint16_t conn_handle;int status;} enc_change;};
typedef struct {uint32_t token;uint16_t connection;bool closing,secure;} link;
static link current={.token=42,.connection=1};
static struct ble_gap_conn_desc state;
static int lookup_error;
static unsigned failures, successes;
static uint8_t failed_code;
static link *by_handle(uint16_t h) {return h==current.connection ? &current:0;}
static int ble_gap_conn_find(uint16_t h,struct ble_gap_conn_desc *out) {
    assert(h==1);*out=state;return lookup_error;
}
static void fail(link *l,uint8_t code) {assert(l==&current);failed_code=code;failures++;}
static void security_ready(link *l) {assert(l==&current);successes++;}
static int encryption_changed(struct ble_gap_event *event) {link *l;
''' + encryption + r'''
}
static uint8_t failure(int status) {
    struct ble_gap_event e={.enc_change={.conn_handle=1,.status=status}};
    unsigned before=failures;
    assert(!encryption_changed(&e) && failures==before+1 && !successes && !current.secure);
    return failed_code;
}
int main(void) {
    // Rejected keys, or a peer that wants to pair again, fail authentication.
    const int rejected[]={BLE_HS_SM_US_ERR(0x0b),BLE_HS_SM_PEER_ERR(0x03),BLE_HS_HCI_ERR(BLE_ERR_AUTH_FAIL),
        BLE_HS_HCI_ERR(BLE_ERR_PINKEY_MISSING),BLE_HS_HCI_ERR(BLE_ERR_CONN_TERM_MIC)};
    for(unsigned i=0;i<sizeof rejected/sizeof *rejected;i++) assert(failure(rejected[i])==CORDIAL_BLE_AUTH);
    // A link that fails or drops while encryption starts can reconnect.
    const int link_level[]={BLE_HS_ETIMEOUT,BLE_HS_ENOTCONN,BLE_HS_ENOMEM,BLE_HS_HCI_ERR(0x08),
        BLE_HS_HCI_ERR(0x13),BLE_HS_HCI_ERR(0x16),BLE_HS_HCI_ERR(0x22),BLE_HS_HCI_ERR(0x28),
        BLE_HS_HCI_ERR(0x3b),BLE_HS_HCI_ERR(0x3e),BLE_HS_ATT_ERR(0x05)};
    for(unsigned i=0;i<sizeof link_level/sizeof *link_level;i++) assert(failure(link_level[i])==CORDIAL_BLE_CONNECTION);
    struct ble_gap_event e={.enc_change={.conn_handle=1}};
    state.sec_state.encrypted=true;
    assert(!encryption_changed(&e) && failed_code==CORDIAL_BLE_AUTH && !successes && !current.secure);
    state.sec_state.bonded=true;
    unsigned before=failures;
    assert(!encryption_changed(&e) && failures==before && successes==1 && current.secure);
    // A link that is gone before its state can be read is a connection failure.
    current.secure=false;lookup_error=7;
    assert(!encryption_changed(&e) && failures==before+1 && failed_code==CORDIAL_BLE_CONNECTION);
    current.closing=true;
    assert(!encryption_changed(&e) && failures==before+1);
    return 0;
}
''')

    def test_native_disconnect_during_encryption_reports_rejected_keys_only(self):
        source = (ROOT / "platforms/esp32s3/components/platform/nimble.c").read_text()
        classify = source[source.index("static uint8_t security_error("):source.index("static void fail(")]
        disconnect = source[source.index("    case BLE_GAP_EVENT_DISCONNECT: {"):source.index("    case BLE_GAP_EVENT_CONN_UPDATE:")]
        disconnect = disconnect[disconnect.index("{")+1:disconnect.rindex("}")]
        run_c(NIMBLE_SECURITY + classify + r'''
#include <string.h>
#define BLE_HS_CONN_HANDLE_NONE 0xffff
struct ble_gap_event {struct {struct {uint16_t conn_handle;} conn;int reason;} disconnect;};
typedef struct {uint32_t token;uint16_t connection;uint8_t error;bool closing,reported;} link;
static link current;
static struct {uint32_t attempt;uint16_t handle;} incoming={.handle=BLE_HS_CONN_HANDLE_NONE};
static bool auto_consumed, stored=true;
static int incoming_timeout;
static uint8_t code;
static void ble_npl_callout_stop(int *c) {(void)c;}
static void schedule_radio(void) {}
static void retry_budget_changed(void) {}
#define finish_lengthening(...) ((void)0)
static bool bonds(const void *absent) {(void)absent;return stored;}
static link *by_handle(uint16_t h) {return h==1 && current.token ? &current:0;}
static void emit(const cordial_ble_event *e) {assert(e->kind==CORDIAL_BLE_DISCONNECTED && e->token==42);code=e->code;}
static int disconnected(struct ble_gap_event *event) {link *l;
''' + disconnect + r'''
}
static uint8_t drop(link state,int reason) {
    current=state;code=0xff;
    struct ble_gap_event e={.disconnect={.conn={.conn_handle=1},.reason=reason}};
    assert(!disconnected(&e) && !current.token);
    return code;
}
int main(void) {
    const link securing={.token=42,.connection=1};
    assert(drop(securing,BLE_HS_HCI_ERR(BLE_ERR_CONN_TERM_MIC))==CORDIAL_BLE_AUTH);
    assert(drop(securing,BLE_HS_HCI_ERR(BLE_ERR_PINKEY_MISSING))==CORDIAL_BLE_AUTH);
    assert(drop(securing,BLE_HS_HCI_ERR(BLE_ERR_AUTH_FAIL))==CORDIAL_BLE_AUTH);
    assert(drop(securing,BLE_HS_HCI_ERR(0x08))==CORDIAL_BLE_CONNECTION);
    assert(drop(securing,BLE_HS_HCI_ERR(0x13))==CORDIAL_BLE_CONNECTION);
    // An encryption failure already classified as a link failure is upgraded
    // when the peer's reason shows rejected keys.
    link failed=securing;failed.error=CORDIAL_BLE_CONNECTION;failed.closing=true;
    assert(drop(failed,BLE_HS_HCI_ERR(BLE_ERR_CONN_TERM_MIC))==CORDIAL_BLE_AUTH);
    // Established links and requested disconnects keep their own result.
    link secure=securing;secure.reported=true;
    assert(drop(secure,BLE_HS_HCI_ERR(BLE_ERR_CONN_TERM_MIC))==CORDIAL_BLE_CONNECTION);
    link closing=securing;closing.closing=true;
    assert(drop(closing,BLE_HS_HCI_ERR(BLE_ERR_AUTH_FAIL))==CORDIAL_BLE_OK);
    link storage=securing;storage.error=CORDIAL_BLE_STORAGE;storage.closing=true;
    assert(drop(storage,BLE_HS_HCI_ERR(BLE_ERR_AUTH_FAIL))==CORDIAL_BLE_STORAGE);
    stored=false;
    assert(drop(securing,BLE_HS_HCI_ERR(BLE_ERR_AUTH_FAIL))==CORDIAL_BLE_STORAGE);
    return 0;
}
''')

# NimBLE's security status encoding, as in host/ble_hs.h and nimble/ble.h.
NIMBLE_SECURITY = r'''
#include <assert.h>
#include <stdbool.h>
#include "ble.h"
#define BLE_HS_ETIMEOUT 13
#define BLE_HS_ENOTCONN 7
#define BLE_HS_ENOMEM 6
#define BLE_HS_ERR_ATT_BASE 0x100
#define BLE_HS_ERR_HCI_BASE 0x200
#define BLE_HS_ERR_SM_US_BASE 0x400
#define BLE_HS_ERR_SM_PEER_BASE 0x500
#define BLE_HS_ERR_HW_BASE 0x600
#define BLE_HS_ATT_ERR(x) ((x) ? BLE_HS_ERR_ATT_BASE + (x) : 0)
#define BLE_HS_HCI_ERR(x) ((x) ? BLE_HS_ERR_HCI_BASE + (x) : 0)
#define BLE_HS_SM_US_ERR(x) ((x) ? BLE_HS_ERR_SM_US_BASE + (x) : 0)
#define BLE_HS_SM_PEER_ERR(x) ((x) ? BLE_HS_ERR_SM_PEER_BASE + (x) : 0)
#define BLE_ERR_AUTH_FAIL 0x05
#define BLE_ERR_PINKEY_MISSING 0x06
#define BLE_ERR_CONN_TERM_MIC 0x3d
'''

if __name__ == "__main__":
    unittest.main()

"""Exercise native privacy changes against asynchronous initiation and HCI failures."""
import unittest

from test_native_ble import ROOT, run_c


PREFIX = r'''
#include <assert.h>
#include <stdbool.h>
#include <string.h>
#include "ble.h"
enum { BLE_HS_ENOMEM=1, BLE_HS_ENOENT=2, BLE_HS_EBUSY=3, BLE_HS_ESTORE_FAIL=4,
    BLE_HS_EBADDATA=5, BLE_HS_ETIMEOUT=6, BLE_HS_ETIMEOUT_HCI=7, BLE_HS_EALREADY=8,
    BLE_HS_EPREEMPTED=9, BLE_HS_ENOTSYNCED=10, BLE_ERR_MEM_CAPACITY=7,
    BLE_ERR_CMD_DISALLOWED=12, BLE_ERR_CONN_SPVN_TMO=8, BLE_ERR_UNK_CONN_ID=2,
    BLE_STORE_OBJ_TYPE_PEER_SEC=1 };
#define BLE_HS_HCI_ERR(x) (0x200+(x))
typedef struct {uint8_t type,val[6];} ble_addr_t;
struct ble_gap_conn_desc {ble_addr_t peer_id_addr;};
'''


class PrivacyTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.native = (ROOT / "platforms/esp32s3/components/platform/nimble.c").read_text()

    def test_controller_removal_precedes_host_deletion_and_failure_is_retryable(self):
        unpair = self.native[self.native.index("static int unpair_view("):
                             self.native.index("static int start_scan(")]
        run_c(PREFIX + r'''
union ble_store_key {struct {ble_addr_t peer_addr;} sec;};
union ble_store_value {struct {bool irk_present;} sec;};
static bool live,stored=true,has_irk=true,controller=true,dirty;
static int removal_error,delete_error,read_error,removes,deletes;
static int ble_gap_conn_find_by_addr(const ble_addr_t *p,struct ble_gap_conn_desc *d) {
    (void)p;(void)d;return live?0:BLE_HS_ENOENT;
}
static bool cordial_bonds_dirty(const ble_addr_t *p) {(void)p;return dirty;}
static int cordial_bonds_read(int type,const union ble_store_key *key,union ble_store_value *value) {
    assert(type==BLE_STORE_OBJ_TYPE_PEER_SEC && key->sec.peer_addr.type==1);
    if(read_error)return read_error;
    value->sec.irk_present=has_irk;return stored?0:BLE_HS_ENOENT;
}
static int ble_hs_pvcy_remove_entry(uint8_t type,const uint8_t *address) {
    assert(type==1 && address[0]==42);removes++;
    if(removal_error)return removal_error;
    if(!controller)return BLE_HS_HCI_ERR(BLE_ERR_UNK_CONN_ID);
    controller=false;return 0;
}
static int ble_store_util_delete_peer(const ble_addr_t *p) {
    (void)p;assert(!controller || !has_irk);deletes++;
    if(delete_error)return delete_error;
    stored=false;return 0;
}
static void cordial_bonds_clean(const ble_addr_t *p) {(void)p;dirty=false;}
''' + unpair + r'''
int main(void) {
    ble_addr_t p={.type=1,.val={42}};
    live=true;assert(unpair_view(&p)==BLE_HS_EBUSY && !removes && !deletes);
    live=false;removal_error=BLE_HS_HCI_ERR(BLE_ERR_CMD_DISALLOWED);
    assert(unpair_view(&p)==removal_error && stored && controller && !deletes);
    removal_error=0;assert(!unpair_view(&p) && !stored && !controller && deletes==1);
    assert(!unpair_view(&p) && removes==2 && deletes==2);
    // A failed replacement retains its dirty identity even if host keys are absent.
    dirty=true;controller=true;removal_error=0x212;
    assert(unpair_view(&p)==0x212 && !stored && dirty && controller && deletes==2);
    removal_error=0;delete_error=BLE_HS_ESTORE_FAIL;
    assert(unpair_view(&p)==delete_error && !stored && dirty && !controller);
    // Removing the already absent controller entry is an idempotent retry.
    delete_error=0;assert(!unpair_view(&p) && !stored && !dirty && !controller);
    stored=true;has_irk=false;int before=removes;
    assert(!unpair_view(&p) && removes==before);
    stored=dirty=has_irk=controller=true;before=removes;int deleted=deletes;
    read_error=BLE_HS_ESTORE_FAIL;assert(unpair_view(&p)==BLE_HS_ESTORE_FAIL);
    assert(stored && dirty && has_irk && controller && removes==before && deletes==deleted);
}
''')

    def test_privacy_commands_wait_for_auto_completion_without_reordering_commands(self):
        cancel = self.native[self.native.index("static int cancel_auto("):
                             self.native.index("static void clear_auto_retry(")]
        reconcile = self.native[self.native.index("typedef struct {\n    uint16_t handles["):
                                self.native.index("static interval_load connection_load(")]
        callbacks = self.native[self.native.index("static int auto_gap(struct ble_gap_event *event"):
                                self.native.index("    case BLE_GAP_EVENT_DISC: {")]
        callbacks += self.native[self.native.index("    case BLE_GAP_EVENT_CONNECT:"):
                                 self.native.index("        if(incoming.handle==event->disconnect.conn.conn_handle)")]
        process = self.native[self.native.index("static bool changes_privacy("):
                              self.native.index("static void synced(")]
        run_c(PREFIX + r'''
#define pdTRUE 1
#define BLE_HS_CONN_HANDLE_NONE 65535
#define BLE_HS_ENOTCONN 11
#define BLE_HS_EAPP 12
#define BLE_ERR_REM_USER_CONN_TERM 0x13
typedef uint32_t ble_npl_time_t;
struct ble_npl_event {int unused;};
enum {BLE_GAP_EVENT_CONNECT,BLE_GAP_EVENT_DISCONNECT};
struct ble_gap_event {
    int type;
    struct {int status;uint16_t conn_handle;} connect;
    struct {struct {uint16_t conn_handle;} conn;} disconnect;
};
typedef struct {int (*callback)(struct ble_gap_event *,void *);void *arg;} gap_target;
union ble_store_key {struct {ble_addr_t peer_addr;} sec;};
union ble_store_value {struct {bool irk_present;} sec;};
typedef struct {uint16_t connection;bool started,closing;uint8_t error;} link;
static link links[MYNEWT_VAL(BLE_MAX_CONNECTIONS)];
static bool is_synced=true,auto_active,auto_cancel,live,equal,dirty,has_irk=true,stored=true;
static struct {bool busy,cancelling;gap_target target;} master;
static gap_target acl;
static struct {uint16_t handle;uint32_t attempt;bool fast;} incoming={.handle=BLE_HS_CONN_HANDLE_NONE};
static bool create_waiting,create_armed,scheduled,auto_consumed;
static uint32_t auto_attempt,next_attempt;
static unsigned create_deadline;
static int create_timeout,incoming_timeout,delayed;
static int commands,cancel_error,cancels,resumes,executed,failed,last_status,read_error;
static cordial_ble_command queue[8];static unsigned count,order[9];
static int xQueuePeek(int q,cordial_ble_command *c,int wait) {
    (void)q;(void)wait;if(!count)return 0;*c=queue[0];return pdTRUE;
}
static int xQueueReceive(int q,cordial_ble_command *c,int wait) {
    if(!xQueuePeek(q,c,wait))return 0;
    memmove(queue,queue+1,--count*sizeof(*queue));return pdTRUE;
}
static int ble_gap_conn_cancel(void) {
    cancels++;
    if(!master.busy)return BLE_HS_EALREADY;
    if(master.cancelling)return BLE_HS_HCI_ERR(BLE_ERR_CMD_DISALLOWED);
    master.cancelling=!cancel_error;return cancel_error;
}
static bool ble_gap_conn_active(void) {return master.busy;}
static int auto_gap(struct ble_gap_event *,void *);
static int gap(struct ble_gap_event *,void *);
static void begin_create(bool automatic) {
    assert(!master.busy && !acl.callback && !auto_active && !links[0].started);
    master.busy=true;auto_active=automatic;
    if(automatic)master.target=(gap_target){auto_gap,(void *)(uintptr_t)++auto_attempt};
    else {
        master.target=(gap_target){gap,(void *)(uintptr_t)7};
        links[0]=(link){.started=true,.connection=BLE_HS_CONN_HANDLE_NONE};
    }
}
static void hci_complete(void) {
    assert(master.busy);acl=master.target;
    memset(&master,0,sizeof master);
}
static void complete_create(int status) {
    assert(master.busy && status);gap_target target=master.target;
    memset(&master,0,sizeof master);
    struct ble_gap_event event={.type=BLE_GAP_EVENT_CONNECT,.connect={.status=status}};
    target.callback(&event,target.arg);
}
static void complete_acl(bool success) {
    assert(acl.callback);gap_target target=acl;acl=(gap_target){0};live=success;
    struct ble_gap_event event={.type=success ? BLE_GAP_EVENT_CONNECT:BLE_GAP_EVENT_DISCONNECT,
        .connect={.conn_handle=42},.disconnect={.conn={.conn_handle=42}}};
    target.callback(&event,target.arg);
}
static void schedule_radio(void) {scheduled=true;}
static void delay_auto(void) {delayed++;}
static link *by_handle(uint16_t handle) {(void)handle;return NULL;}
static link *by_token(uint32_t token) {return token==7 ? &links[0]:NULL;}
static void fail(link *l,uint8_t error) {(void)l;(void)error;assert(false);}
static void connected(link *l) {(void)l;assert(false);}
static bool retry_direct(link *l,int status) {(void)l;(void)status;assert(false);return false;}
static bool defer_auto(int status) {(void)status;return false;}
static void clear_auto_retry(void) {}
static bool fast_reconnect_peer(const ble_addr_t *p) {(void)p;return false;}
static cordial_ble_peer peer(ble_addr_t p) {return (cordial_ble_peer){.random=p.type};}
static void emit(const cordial_ble_event *e) {assert(e->kind==CORDIAL_BLE_INCOMING && e->number);}
static void ble_hs_lock(void) {}
static void ble_hs_unlock(void) {}
static void ble_gap_conn_foreach_handle(int (*collect)(uint16_t,void *),void *arg) {
    if(acl.callback || live)collect(42,arg);
}
static int ble_gap_terminate(uint16_t handle,int reason) {(void)handle;(void)reason;assert(false);return 0;}
static int ble_gap_conn_find(uint16_t handle,struct ble_gap_conn_desc *d) {
    assert(handle==42 && live);*d=(struct ble_gap_conn_desc){0};return 0;
}
static unsigned ble_npl_time_ms_to_ticks32(unsigned ms) {return ms;}
static unsigned ble_npl_time_get(void) {return 0;}
static int ble_npl_callout_reset(int *timer,unsigned ms) {
    if(timer==&create_timeout){assert(ms==1000 || ms==5000);create_armed=true;}
    else assert(timer==&incoming_timeout && ms==5000);
    return 0;
}
static void ble_npl_callout_stop(int *timer) {assert(timer==&create_timeout);create_armed=false;}
static bool ble_npl_callout_is_active(int *timer) {assert(timer==&create_timeout);return create_armed;}
static void update_radio_wake(bool refused) {assert(!refused);}
static int ble_gap_conn_find_by_addr(const ble_addr_t *p,struct ble_gap_conn_desc *d) {
    (void)p;(void)d;return live?0:BLE_HS_ENOENT;
}
static bool cordial_bonds_same_privacy(const uint8_t *data,unsigned length) {(void)data;(void)length;return equal;}
static bool cordial_bonds_dirty(const ble_addr_t *p) {(void)p;return dirty;}
static ble_addr_t address(cordial_ble_peer p) {ble_addr_t a={.type=p.random};for(unsigned i=0;i<6;i++)a.val[i]=p.address[5-i];return a;}
static int cordial_bonds_read(int type,const union ble_store_key *key,union ble_store_value *value) {
    assert(type==BLE_STORE_OBJ_TYPE_PEER_SEC);(void)key;
    if(read_error)return read_error;
    value->sec.irk_present=has_irk;return stored?0:BLE_HS_ENOENT;
}
static void bond_complete(const cordial_ble_command *c,int status) {assert(c->request);failed++;last_status=status;}
static void command(const cordial_ble_command *c) {order[executed++]=c->kind;}
static bool resume_radio(void) {assert(!count);resumes++;return false;}
''' + cancel + reconcile + callbacks + r'''
        return 0;
    }
    }
    assert(false);return 0;
}
''' + process + r'''
static void run_pass(void) {scheduled=false;process_commands(NULL);}
static void run_scheduled(void) {assert(scheduled);run_pass();}
int main(void) {
    queue[0]=(cordial_ble_command){.kind=CORDIAL_BLE_FORGET,.request=1};
    queue[1]=(cordial_ble_command){.kind=CORDIAL_BLE_CONNECT,.request=2};count=2;
    begin_create(true);
    run_pass();assert(count==2 && cancels==1 && auto_cancel && !executed && !resumes);
    // HCI completion alone does not retire the app's automatic initiation.
    hci_complete();run_pass();assert(count==2 && cancels==1 && !executed && create_waiting && create_armed);
    complete_acl(false);assert(!auto_active && !auto_cancel && delayed==1);
    run_scheduled();
    assert(!create_waiting && !create_armed);
    assert(!count && executed==2 && order[0]==CORDIAL_BLE_FORGET && order[1]==CORDIAL_BLE_CONNECT && resumes==1);

    cordial_ble_command c={.kind=CORDIAL_BLE_IMPORT,.length=145,.request=3};
    c.data[8]=2;c.data[9]=1;equal=true;
    assert(!changes_privacy(&c));dirty=true;assert(changes_privacy(&c));
    live=true;assert(!changes_privacy(&c));live=false;
    c.length=144;assert(!changes_privacy(&c));c.length=145;
    queue[0]=c;count=1;
    begin_create(true);assert(!ble_gap_conn_cancel());
    run_pass();
    assert(count==1 && master.busy && !acl.callback && !live && auto_cancel && cancels==3 && executed==2 && !scheduled);
    complete_create(BLE_HS_EAPP);assert(count==1 && executed==2);
    run_scheduled();assert(!count && executed==3 && order[2]==CORDIAL_BLE_IMPORT);

    // A real cancellation failure returns that failure without deleting anything.
    queue[0]=(cordial_ble_command){.kind=CORDIAL_BLE_FORGET,.request=4};count=1;
    begin_create(true);cancel_error=BLE_HS_ENOMEM;run_pass();
    assert(!count && failed==1 && last_status==BLE_HS_ENOMEM && executed==3);
    // An unrelated manual connection attempt is preserved and the caller can retry.
    complete_create(BLE_HS_EAPP);count=1;begin_create(false);run_pass();
    assert(!count && failed==2 && last_status==BLE_HS_EBUSY && executed==3);
    complete_create(BLE_HS_EPREEMPTED);
    // The controller can finish before cancel. The import uses the live link.
    queue[0]=(cordial_ble_command){.kind=CORDIAL_BLE_FORGET,.request=5};
    c.request=6;queue[1]=c;count=2;begin_create(true);hci_complete();cancel_error=0;
    int before=cancels;run_pass();assert(count==2 && auto_cancel && cancels==before+1);
    complete_acl(true);assert(!auto_active && !auto_cancel && incoming.handle==42 && !changes_privacy(&c));
    run_scheduled();
    assert(!count && executed==5 && order[3]==CORDIAL_BLE_FORGET && order[4]==CORDIAL_BLE_IMPORT);
    // A clean peer without an IRK does not interrupt either initiator.
    live=dirty=has_irk=false;incoming.handle=BLE_HS_CONN_HANDLE_NONE;
    c=(cordial_ble_command){.kind=CORDIAL_BLE_FORGET,.request=7};
    int cancelled=cancels,failures=failed;
    for(int automatic=0;automatic<2;automatic++) {
        begin_create(automatic);queue[0]=c;count=1;run_pass();
        assert(!count && !auto_cancel && cancels==cancelled && failed==failures);
        complete_create(automatic ? BLE_HS_EAPP:BLE_HS_EPREEMPTED);
    }
    assert(executed==7 && order[5]==CORDIAL_BLE_FORGET && order[6]==CORDIAL_BLE_FORGET);
    stored=false;assert(!changes_privacy(&c));
    dirty=true;assert(changes_privacy(&c));
    read_error=BLE_HS_ESTORE_FAIL;
    assert(!changes_privacy(&c));
    queue[0]=c;count=1;run_pass();
    assert(!count && cancels==cancelled && executed==8);
    read_error=0;begin_create(true);
    queue[0]=c;count=1;run_pass();assert(count==1 && auto_cancel);
    master.busy=master.cancelling=false; // The controller drops the create without a callback.
    run_pass();
    assert(!count && !auto_active && !auto_cancel && cancels==cancelled+1 && executed==9 && delayed==2);
}
''')

    def test_bond_errors_keep_radio_busy_capacity_timeout_and_storage_distinct(self):
        errors = self.native[self.native.index("static uint8_t bond_error("):
                             self.native.index("static void complete(")]
        run_c(PREFIX + r'''
static cordial_ble_event last;
static void emit(const cordial_ble_event *e) {last=*e;}
''' + errors + r'''
int main(void) {
    assert(bond_error(0)==CORDIAL_BLE_OK);
    assert(bond_error(BLE_HS_ENOMEM)==CORDIAL_BLE_CAPACITY);
    assert(bond_error(0x207)==CORDIAL_BLE_CAPACITY);
    assert(bond_error(BLE_HS_EBUSY)==CORDIAL_BLE_BUSY);
    assert(bond_error(BLE_HS_EALREADY)==CORDIAL_BLE_BUSY);
    assert(bond_error(BLE_HS_EPREEMPTED)==CORDIAL_BLE_BUSY);
    assert(bond_error(0x20c)==CORDIAL_BLE_BUSY);
    assert(bond_error(BLE_HS_ETIMEOUT)==CORDIAL_BLE_TIMEOUT);
    assert(bond_error(BLE_HS_ETIMEOUT_HCI)==CORDIAL_BLE_TIMEOUT);
    assert(bond_error(0x208)==CORDIAL_BLE_TIMEOUT);
    assert(bond_error(BLE_HS_ESTORE_FAIL)==CORDIAL_BLE_STORAGE);
    assert(bond_error(BLE_HS_EBADDATA)==CORDIAL_BLE_STORAGE);
    assert(bond_error(BLE_HS_ENOENT)==CORDIAL_BLE_STORAGE);
    assert(bond_error(0x212)==CORDIAL_BLE_RADIO);
    assert(bond_error(BLE_HS_ENOTSYNCED)==CORDIAL_BLE_RADIO);
    cordial_ble_command c={.kind=CORDIAL_BLE_IMPORT,.request=42};
    bond_complete(&c,0x212);assert(last.kind==CORDIAL_BLE_BOND_RESULT && last.request==42 && last.code==CORDIAL_BLE_RADIO);
    c.kind=CORDIAL_BLE_FORGET;bond_complete(&c,BLE_HS_ETIMEOUT);
    assert(last.kind==CORDIAL_BLE_FORGOTTEN && last.code==CORDIAL_BLE_TIMEOUT);
}
''')


if __name__ == "__main__":
    unittest.main()

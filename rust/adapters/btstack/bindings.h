#include "btstack_config.h"

#ifdef ENABLE_CLASSIC
// The connection lookup is static in the HID host translation unit.
#include "classic_output.c"
#endif

#include "ad_parser.h"
#include "bluetooth_data_types.h"
#include "bluetooth_gatt.h"
#include "btstack_debug.h"
#include "btstack_event.h"
#include "btstack_hid.h"
#include "btstack_hid_parser.h"
#include "btstack_memory.h"
#include "btstack_tlv.h"
#include "hci.h"
#include "l2cap.h"
#include "ble/att_server.h"
#include "ble/le_device_db.h"
#include "ble/sm.h"
#include "host.h"

static inline const uint8_t *cordial_btstack_att_db(void) {
    return profile_data;
}

#pragma once
#include <stdint.h>
#include <stdbool.h>
#include "esp_err.h"
#include "sdkconfig.h"

#include "esp_flash.h"
#include "esp_flash_chips/esp_flash_types.h"
enum { CORDIAL_FLASH_START_NO_READ = ESP_FLASH_START_FLAG_NO_READ };
#include "esp_flash_chips/spi_flash_chip_driver.h"
#include "esp_flash_chips/spi_flash_chip_generic.h"
#include "esp_flash_chips/spi_flash_chip_gd.h"
#include "esp_flash_chips/spi_flash_chip_mxic.h"
#include "esp_private/usb_phy.h"
#include "soc/interrupts.h"
#include "soc/system_reg.h"
#include "soc/usb_dwc_struct.h"
#include "soc/rtc_cntl_reg.h"
#include "esp_private/periph_ctrl.h"
#include "hal/usb_wrap_ll.h"
#include "hal/usb_serial_jtag_ll.h"
#include "esp_rom_sys.h"
#include "esp_bt.h"

#if CONFIG_BT_CONTROLLER_ONLY
esp_err_t cordial_esp_controller_init(void);
#endif

#if CONFIG_BT_NIMBLE_ENABLED
#include "nimble/ble.h"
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
#include "host/util/util.h"
#include "store/config/ble_store_config.h"
#include "os/os_mbuf.h"
void ble_store_config_init(void);
int ble_hs_pvcy_remove_entry(uint8_t addr_type, const uint8_t *addr);
void ble_hs_lock(void);
void ble_hs_unlock(void);
void ble_gap_conn_foreach_handle(ble_gap_conn_foreach_handle_fn *, void *);
int ble_uuid_flat(const ble_uuid_t *, void *);
int ble_uuid_length(const ble_uuid_t *);
#endif

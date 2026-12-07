#include <stddef.h>
#include "esp_bt.h"

esp_err_t cordial_esp_controller_init(void) {
    esp_bt_controller_config_t config = BT_CONTROLLER_INIT_CONFIG_DEFAULT();
    return esp_bt_controller_init(&config);
}

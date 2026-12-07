#include "cyw43.h"
#include "hardware/clocks.h"
#include "hardware/dma.h"
#include "hardware/pio.h"

const uint8_t *cordial_radio_cached_mac(void) {
    return cyw43_state.mac;
}

void cordial_radio_reserve_resources(uint32_t sys_hz) {
    // Embassy configures the clocks. Only update the SDK's recorded frequency.
    clock_set_reported_hz(clk_sys, sys_hz);
    // The driver gets PIO0 and DMA0/2. DMA1 belongs to flash storage.
    for (uint i = 0; i < NUM_DMA_CHANNELS; ++i) {
        if (i != 0 && i != 2) dma_channel_claim(i);
    }
    for (uint i = 1; i < NUM_PIOS; ++i) {
        pio_claim_sm_mask(pio_get_instance(i), 0xf);
    }
}

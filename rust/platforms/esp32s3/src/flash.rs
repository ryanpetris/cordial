//! Main-flash capacity is measured before the application registers partitions.
use cordial_esp_platform::flash::{self, Driver, Probe};
use esp_idf_sys::platform as sys;
use std::ptr;

struct Flash(*mut sys::esp_flash_t);
impl Probe for Flash {
    fn physical(&mut self) -> Result<u32, i32> {
        let mut bytes = 0;
        let status = unsafe { sys::esp_flash_get_physical_size(ptr::null_mut(), &mut bytes) };
        // The SDK can fill the output before its end hook fails. Failed
        // output is not a measurement and must not prevent another attempt.
        if status == 0 { Ok(bytes) } else { Err(status) }
    }
    fn retryable(&self, error: i32) -> bool {
        [
            i64::from(sys::ESP_ERR_FLASH_UNSUPPORTED_CHIP),
            i64::from(sys::ESP_ERR_FLASH_NO_RESPONSE),
            i64::from(sys::ESP_ERR_TIMEOUT),
        ]
        .contains(&i64::from(error))
    }
    fn delay(&mut self) {
        unsafe { sys::vTaskDelay(10 * sys::CONFIG_FREERTOS_HZ / 1000) };
    }
    fn read(&mut self) -> Result<(), i32> {
        let mut byte = 0u8;
        result(unsafe { sys::esp_flash_read(ptr::null_mut(), (&mut byte as *mut u8).cast(), 0, 1) })
    }
    fn addressing(&mut self) -> Result<(), i32> {
        result(unsafe { check_addressing(self.0) })
    }
}
fn result(status: i32) -> Result<(), i32> {
    if status == 0 { Ok(()) } else { Err(status) }
}
// Capability discovery can read SFDP. The operation hooks and host setup match
// ESP-IDF; all code between start and end executes with flash cache disabled.
#[unsafe(link_section = ".iram1.text")]
#[inline(never)]
unsafe fn check_addressing(chip: *mut sys::esp_flash_t) -> i32 {
    let driver = unsafe { &*(*chip).chip_drv };
    let Some(caps) = driver.get_chip_caps else {
        return sys::ESP_ERR_NOT_SUPPORTED;
    };
    let Some(os) = (unsafe { (*chip).os_func.as_ref() }) else {
        return sys::ESP_ERR_FLASH_NOT_INITIALISED;
    };
    let (Some(start), Some(end)) = (os.start, os.end) else {
        return sys::ESP_ERR_FLASH_NOT_INITIALISED;
    };
    let data = unsafe { (*chip).os_func_data };
    let host = unsafe { (*chip).host };
    let Some(configure) = (unsafe { (*(*host).driver).dev_config }) else {
        return sys::ESP_ERR_NOT_SUPPORTED;
    };
    let status = unsafe { start(data, sys::CORDIAL_FLASH_START_NO_READ) };
    if status != 0 {
        return status;
    }
    unsafe { configure(host) };
    let flags = unsafe { caps(chip) };
    let status = unsafe { end(data) };
    if status != 0 {
        return status;
    }
    if flags & sys::spi_flash_caps_t_SPI_FLASH_CHIP_CAP_32MB_SUPPORT != 0 {
        0
    } else {
        sys::ESP_ERR_NOT_SUPPORTED
    }
}
pub fn capacity(minimum: u32) -> Result<flash::Capacity, i32> {
    let chip = unsafe { sys::esp_flash_default_chip };
    let Some(value) = (unsafe { chip.as_ref() }) else {
        return Err(sys::ESP_ERR_FLASH_NOT_INITIALISED);
    };
    let Some(driver) = (unsafe { value.chip_drv.as_ref() }) else {
        return Err(sys::ESP_ERR_FLASH_NOT_INITIALISED);
    };
    if value.size == 0 {
        return Err(sys::ESP_ERR_FLASH_NOT_INITIALISED);
    }
    // IDF caches the boot identification before replacing size with the image
    // minimum. The SDK's density decoders have no public pure API.
    let kind = if driver.detect_size.is_some_and(|f| {
        std::ptr::fn_addr_eq(
            f,
            sys::spi_flash_chip_generic_detect_size
                as unsafe extern "C" fn(*mut sys::esp_flash_t, *mut u32) -> i32,
        )
    }) {
        Driver::Generic
    } else if ptr::eq(value.chip_drv, ptr::addr_of!(sys::esp_flash_chip_mxic)) {
        Driver::Mxic
    } else if ptr::eq(value.chip_drv, ptr::addr_of!(sys::esp_flash_chip_gd)) {
        Driver::Gd
    } else {
        Driver::Unknown
    };
    let size = flash::capacity(
        &mut Flash(chip),
        minimum,
        value.size,
        flash::cached_capacity(value.chip_id, kind),
    )
    .map_err(|e| match e {
        flash::Error::InvalidSize => sys::ESP_ERR_INVALID_SIZE,
        flash::Error::Sdk(e) => e,
    })?;
    unsafe {
        (*chip).size = size.addressable;
    }
    Ok(size)
}

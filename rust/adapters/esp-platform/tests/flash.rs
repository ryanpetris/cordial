//! Run the firmware's flash SDK boundary against deterministic driver hooks.
extern crate self as esp_idf_sys;
#[path = "../../../platforms/esp32s3/src/flash.rs"]
mod flash;
#[allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    clippy::missing_safety_doc
)]
pub mod platform {
    use std::{ffi::c_void, ptr, sync::Mutex};
    pub const ESP_ERR_INVALID_SIZE: i32 = 1;
    pub const ESP_ERR_NOT_SUPPORTED: i32 = 2;
    pub const ESP_ERR_FLASH_NOT_INITIALISED: i32 = 3;
    pub const ESP_ERR_FLASH_UNSUPPORTED_CHIP: i32 = 4;
    pub const ESP_ERR_FLASH_NO_RESPONSE: i32 = 5;
    pub const ESP_ERR_TIMEOUT: i32 = 6;
    pub const CORDIAL_FLASH_START_NO_READ: u32 = 2;
    pub const CONFIG_FREERTOS_HZ: u32 = 1000;
    pub const spi_flash_caps_t_SPI_FLASH_CHIP_CAP_32MB_SUPPORT: u32 = 2;
    pub struct Driver {
        pub get_chip_caps: Option<unsafe extern "C" fn(*mut esp_flash_t) -> u32>,
        pub detect_size: Option<unsafe extern "C" fn(*mut esp_flash_t, *mut u32) -> i32>,
    }
    pub struct HostDriver {
        pub dev_config: Option<unsafe extern "C" fn(*mut Host) -> i32>,
    }
    pub struct Host {
        pub driver: *const HostDriver,
    }
    pub struct Os {
        pub start: Option<unsafe extern "C" fn(*mut c_void, u32) -> i32>,
        pub end: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    }
    pub struct esp_flash_t {
        pub size: u32,
        pub chip_id: u32,
        pub chip_drv: *const Driver,
        pub os_func: *const Os,
        pub os_func_data: *mut c_void,
        pub host: *mut Host,
    }
    pub static mut esp_flash_default_chip: *mut esp_flash_t = ptr::null_mut();
    pub static esp_flash_chip_gd: Driver = Driver {
        get_chip_caps: Some(caps),
        detect_size: Some(other_detect),
    };
    pub static esp_flash_chip_mxic: Driver = Driver {
        get_chip_caps: Some(caps),
        detect_size: Some(other_detect),
    };
    #[inline(never)]
    pub unsafe extern "C" fn spi_flash_chip_generic_detect_size(
        _: *mut esp_flash_t,
        _: *mut u32,
    ) -> i32 {
        panic!("cached identification must not probe")
    }
    #[inline(never)]
    pub unsafe extern "C" fn other_detect(_: *mut esp_flash_t, _: *mut u32) -> i32 {
        99
    }
    #[derive(Default)]
    pub struct State {
        pub physical: u32,
        pub failures: usize,
        pub error: i32,
        pub read_error: i32,
        pub end_error: i32,
        pub start_error: i32,
        pub caps_end_error: i32,
        pub capabilities: u32,
        pub locked: bool,
        pub configured: bool,
        pub probes: usize,
        pub reads: usize,
        pub delays: usize,
        pub starts: usize,
        pub ends: usize,
    }
    pub static STATE: Mutex<State> = Mutex::new(State {
        physical: 0,
        failures: 0,
        error: 0,
        read_error: 0,
        end_error: 0,
        start_error: 0,
        caps_end_error: 0,
        capabilities: 0,
        locked: false,
        configured: false,
        probes: 0,
        reads: 0,
        delays: 0,
        starts: 0,
        ends: 0,
    });
    pub fn set(f: impl FnOnce(&mut State)) {
        f(&mut STATE.lock().unwrap());
    }
    pub unsafe fn vTaskDelay(ticks: u32) {
        assert_eq!(ticks, 10);
        set(|s| s.delays += 1);
    }
    pub unsafe fn esp_flash_get_physical_size(chip: *mut esp_flash_t, bytes: *mut u32) -> i32 {
        assert!(chip.is_null());
        let mut s = STATE.lock().unwrap();
        s.probes += 1;
        if s.probes <= s.failures {
            s.error
        } else {
            unsafe { *bytes = s.physical };
            s.end_error
        }
    }
    pub unsafe fn esp_flash_read(
        chip: *mut esp_flash_t,
        data: *mut c_void,
        offset: u32,
        len: u32,
    ) -> i32 {
        assert!(chip.is_null() && !data.is_null());
        assert_eq!((offset, len), (0, 1));
        let mut s = STATE.lock().unwrap();
        s.reads += 1;
        s.read_error
    }
    pub unsafe extern "C" fn start(arg: *mut c_void, flags: u32) -> i32 {
        assert!(arg.is_null());
        assert_eq!(flags, 2);
        let mut s = STATE.lock().unwrap();
        assert!(!s.locked);
        s.starts += 1;
        if s.start_error == 0 {
            s.locked = true;
            s.configured = false;
        }
        s.start_error
    }
    pub unsafe extern "C" fn end(arg: *mut c_void) -> i32 {
        assert!(arg.is_null());
        let mut s = STATE.lock().unwrap();
        assert!(s.locked);
        s.ends += 1;
        s.locked = false;
        s.caps_end_error
    }
    pub unsafe extern "C" fn configure(host: *mut Host) -> i32 {
        assert!(!host.is_null());
        set(|s| {
            assert!(s.locked);
            s.configured = true;
        });
        0
    }
    pub unsafe extern "C" fn caps(_: *mut esp_flash_t) -> u32 {
        let s = STATE.lock().unwrap();
        assert!(s.locked && s.configured);
        s.capabilities
    }
}
use platform::*;
fn reset(physical: u32) {
    set(|s| {
        *s = State {
            physical,
            capabilities: 2,
            ..Default::default()
        }
    });
}
fn counts() -> (usize, usize, usize, usize, usize) {
    let s = STATE.lock().unwrap();
    (s.probes, s.reads, s.delays, s.starts, s.ends)
}
#[test]
fn sdk_capacity_preserves_retry_hooks_and_bounds() {
    for minimum in [4 * 1048576, 8 * 1048576] {
        let mut driver = Driver {
            get_chip_caps: Some(caps),
            detect_size: Some(spi_flash_chip_generic_detect_size),
        };
        let host_driver = HostDriver {
            dev_config: Some(configure),
        };
        let mut host = Host {
            driver: &host_driver,
        };
        let os = Os {
            start: Some(start),
            end: Some(end),
        };
        let mut chip = esp_flash_t {
            size: minimum,
            chip_id: 0,
            chip_drv: &driver,
            os_func: &os,
            os_func_data: std::ptr::null_mut(),
            host: &mut host,
        };
        unsafe {
            esp_flash_default_chip = &mut chip;
        }
        for mib in (minimum / 1048576..=64).step_by(4) {
            reset(mib * 1048576);
            let value = flash::capacity(minimum).unwrap();
            assert_eq!(value.physical, mib * 1048576);
            assert_eq!(chip.size, value.physical);
            assert_eq!(counts().0, 1);
        }
        for failures in 1..=3 {
            reset(64 * 1048576);
            set(|s| {
                s.failures = failures;
                s.error = 6;
            });
            let v = flash::capacity(minimum).unwrap();
            assert_eq!(v.physical, if failures < 3 { 64 * 1048576 } else { 0 });
            assert_eq!(chip.size, 64 * 1048576);
            assert_eq!(
                (counts().0, counts().1, counts().2),
                (
                    (failures + 1).min(3),
                    usize::from(failures == 3),
                    failures.min(2)
                )
            );
        }
        for error in 4..=6 {
            chip.size = minimum;
            reset(64 * 1048576);
            set(|s| {
                s.failures = 3;
                s.error = error;
            });
            let v = flash::capacity(minimum).unwrap();
            assert_eq!((v.physical, v.addressable), (0, minimum));
        }
        reset(64 * 1048576);
        set(|s| {
            s.failures = 3;
            s.error = 6;
            s.read_error = 99;
        });
        assert_eq!(flash::capacity(minimum), Err(99));
        assert_eq!(chip.size, minimum);
        reset(64 * 1048576);
        set(|s| {
            s.failures = 3;
            s.error = 99;
        });
        assert_eq!(flash::capacity(minimum), Err(99));
        assert_eq!(counts(), (1, 0, 0, 0, 0));
        reset(64 * 1048576);
        set(|s| s.end_error = 6);
        let v = flash::capacity(minimum).unwrap();
        assert_eq!((v.physical, v.addressable), (0, minimum));
        assert_eq!(counts(), (3, 1, 2, 0, 0));
        reset(32 * 1048576);
        set(|s| s.capabilities = 0);
        assert_eq!(flash::capacity(minimum), Err(2));
        assert_eq!(chip.size, minimum);
        driver.get_chip_caps = None;
        chip.chip_drv = &driver;
        reset(32 * 1048576);
        assert_eq!(flash::capacity(minimum), Err(2));
        assert_eq!(counts().3, 0);
        driver.get_chip_caps = Some(caps);
        chip.chip_drv = &driver;
        for physical in [minimum, minimum - 4096, 1048576, 2 * 1048576] {
            chip.size = 2 * minimum;
            reset(physical);
            let v = flash::capacity(minimum).unwrap();
            assert_eq!((v.physical, v.addressable), (physical, 2 * minimum));
            assert_eq!(chip.size, 2 * minimum);
        }
        reset(minimum + 1);
        assert_eq!(flash::capacity(minimum), Err(1));
        assert_eq!(counts().0, 1);
        reset(32 * 1048576);
        set(|s| s.start_error = 6);
        assert_eq!(flash::capacity(minimum), Err(6));
        assert_eq!((counts().3, counts().4), (1, 0));
        reset(32 * 1048576);
        set(|s| s.caps_end_error = 6);
        assert_eq!(flash::capacity(minimum), Err(6));
        assert_eq!((counts().3, counts().4), (1, 1));
        assert!(!STATE.lock().unwrap().locked);
        reset(32 * 1048576);
        assert!(flash::capacity(minimum).is_ok());
        assert_eq!((counts().3, counts().4), (1, 1));
        for (id, bytes, kind) in [
            (0xef4017, 1 << 23, 0),
            (0xef4019, 1 << 25, 0),
            (0xef4020, 1 << 26, 0),
            (0xc8401a, 1 << 26, 1),
            (0xc24018, 1 << 24, 2),
            (0xc28038, 1 << 24, 2),
            (0xc8401f, 1 << 31, 1),
            (0, 0, 0),
            (0xffffff, 0, 0),
            (0xef0000, 0, 0),
            (0x004017, 0, 0),
            (0xff4017, 0, 0),
            (0x1ef4017, 0, 0),
            (0xef401a, 0, 0),
            (0xef400b, 0, 0),
            (0xef4026, 0, 0),
            (0xc84020, 0, 1),
            (0xc24050, 0, 2),
        ] {
            chip.size = minimum;
            chip.chip_id = id;
            chip.chip_drv = match kind {
                1 => &esp_flash_chip_gd,
                2 => &esp_flash_chip_mxic,
                _ => &driver,
            };
            reset(64 * 1048576);
            set(|s| {
                s.failures = 3;
                s.error = 6;
            });
            let v = flash::capacity(minimum).unwrap();
            assert_eq!((v.physical, v.addressable), (0, minimum.max(bytes)));
            assert_eq!((counts().0, counts().2), (3, 2));
            assert_eq!(counts().3, usize::from(v.addressable > 16 * 1048576));
        }
        driver.detect_size = Some(other_detect);
        chip.chip_drv = &driver;
        chip.chip_id = 0xef4018;
        chip.size = minimum;
        reset(64 * 1048576);
        set(|s| {
            s.failures = 3;
            s.error = 6;
        });
        assert_eq!(flash::capacity(minimum).unwrap().addressable, minimum);
        driver.detect_size = Some(spi_flash_chip_generic_detect_size);
        chip.chip_drv = &driver;
        reset(minimum);
        let v = flash::capacity(minimum).unwrap();
        assert_eq!((v.physical, v.addressable), (minimum, 16 * 1048576));
        chip.size = minimum;
        reset(64 * 1048576);
        set(|s| s.end_error = 6);
        let v = flash::capacity(minimum).unwrap();
        assert_eq!((v.physical, v.addressable), (0, 16 * 1048576));
        reset(minimum);
        unsafe {
            esp_flash_default_chip = std::ptr::null_mut();
        }
        assert_eq!(flash::capacity(minimum), Err(3));
        assert_eq!(counts().0, 0);
        unsafe {
            esp_flash_default_chip = &mut chip;
        }
        chip.chip_drv = std::ptr::null();
        unsafe {
            esp_flash_default_chip = &mut chip;
        }
        assert_eq!(flash::capacity(minimum), Err(3));
        chip.chip_drv = &driver;
        chip.size = 0;
        unsafe {
            esp_flash_default_chip = &mut chip;
        }
        assert_eq!(flash::capacity(minimum), Err(3));
        assert_eq!(counts().0, 0);
    }
    unsafe {
        esp_flash_default_chip = std::ptr::null_mut();
    }
}

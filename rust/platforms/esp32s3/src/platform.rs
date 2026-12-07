//! ESP-IDF task, interrupt, and USB hardware boundary.
use esp_idf_sys::{self as sys, platform as hw};
use std::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicPtr, Ordering},
};

// Both cores and interrupt handlers use the SDK spinlock. Rust never borrows
// the lock's contents; FreeRTOS owns its synchronization and nesting count.
static mut CRITICAL: sys::portMUX_TYPE = sys::portMUX_TYPE {
    owner: sys::portMUX_FREE_VAL,
    count: 0,
};
pub(crate) unsafe fn critical_enter() {
    unsafe {
        #[cfg(esp_idf_freertos_check_port_critical_compliance)]
        if sys::xPortInIsrContext() == 0 {
            sys::xPortEnterCriticalTimeoutCompliance(
                ptr::addr_of_mut!(CRITICAL),
                sys::portMUX_NO_TIMEOUT,
            );
            return;
        }
        sys::xPortEnterCriticalTimeout(ptr::addr_of_mut!(CRITICAL), sys::portMUX_NO_TIMEOUT);
    }
}
pub(crate) unsafe fn critical_exit() {
    unsafe {
        #[cfg(esp_idf_freertos_check_port_critical_compliance)]
        if sys::xPortInIsrContext() == 0 {
            sys::vPortExitCriticalCompliance(ptr::addr_of_mut!(CRITICAL));
            return;
        }
        sys::vPortExitCritical(ptr::addr_of_mut!(CRITICAL));
    }
}
pub(crate) fn current_task() -> *mut c_void {
    unsafe { sys::xTaskGetCurrentTaskHandle().cast() }
}
pub(crate) unsafe fn wake(task: *mut c_void) {
    unsafe {
        if sys::xPortInIsrContext() != 0 {
            let mut higher = 0;
            sys::vTaskGenericNotifyGiveFromISR(task.cast(), 0, &mut higher);
            if higher == 1 {
                sys::_frxt_setup_switch();
            }
        } else {
            sys::xTaskGenericNotify(
                task.cast(),
                0,
                0,
                sys::eNotifyAction_eIncrement,
                ptr::null_mut(),
            );
        }
    }
}
pub(crate) fn wait() {
    unsafe { sys::ulTaskGenericNotifyTake(0, 1, u32::MAX) };
}
pub(crate) fn usb_phy() -> i32 {
    let config = hw::usb_phy_config_t {
        controller: hw::usb_phy_controller_t_USB_PHY_CTRL_OTG,
        target: hw::usb_phy_target_t_USB_PHY_TARGET_INT,
        otg_mode: hw::usb_otg_mode_t_USB_OTG_MODE_DEVICE,
        otg_speed: hw::usb_phy_speed_t_USB_PHY_SPEED_FULL,
        ..Default::default()
    };
    let mut phy = ptr::null_mut();
    unsafe { hw::usb_new_phy(&config, &mut phy) }
}
pub(crate) fn usb_registers() -> *mut c_void {
    ptr::addr_of_mut!(hw::USB_DWC).cast()
}
static USB_INTERRUPT: AtomicPtr<sys::intr_handle_data_t> = AtomicPtr::new(ptr::null_mut());
pub(crate) unsafe fn usb_interrupt(
    handler: Option<unsafe extern "C" fn(*mut c_void)>,
    context: *mut c_void,
) -> i32 {
    let mut handle = ptr::null_mut();
    // Flash writes can mask this interrupt. The controller retains FIFO state
    // until it resumes, so the handler and Embassy code need not live in IRAM.
    let status = unsafe {
        sys::esp_intr_alloc(
            hw::periph_interrupt_t_ETS_USB_INTR_SOURCE as i32,
            (sys::ESP_INTR_FLAG_LEVEL1 | sys::ESP_INTR_FLAG_INTRDISABLED) as i32,
            handler,
            context,
            &mut handle,
        )
    };
    if status == 0 {
        USB_INTERRUPT.store(handle, Ordering::Release);
    }
    status
}
pub(crate) fn usb_interrupt_enable(enabled: bool) -> i32 {
    let handle = USB_INTERRUPT.load(Ordering::Acquire);
    unsafe {
        if enabled {
            sys::esp_intr_enable(handle)
        } else {
            sys::esp_intr_disable(handle)
        }
    }
}
#[cfg(feature = "development")]
unsafe fn register(address: u32, set: u32, clear: u32) {
    let p = address as *mut u32;
    unsafe { p.write_volatile((p.read_volatile() & !clear) | set) };
}
#[cfg(feature = "development")]
pub fn bootloader() -> ! {
    unsafe {
        // Embassy owns OTG. End its session and route the internal PHY to
        // Serial/JTAG before ROM entry; RTC routing survives a CPU restart.
        let dctl = ptr::addr_of_mut!(hw::USB_DWC.dctl_reg);
        let mut value = dctl.read_volatile();
        value.__bindgen_anon_1.set_sftdiscon(1);
        dctl.write_volatile(value);
        ptr::addr_of_mut!(hw::USB_DWC.gintmsk_reg.val).write_volatile(0);
        hw::esp_rom_delay_us(20000);
        hw::periph_rcc_enter();
        register(hw::SYSTEM_PERIP_RST_EN0_REG, 1 << hw::SYSTEM_USB_RST_S, 0);
        register(hw::SYSTEM_PERIP_RST_EN0_REG, 0, 1 << hw::SYSTEM_USB_RST_S);
        register(
            hw::SYSTEM_PERIP_CLK_EN0_REG,
            0,
            1 << hw::SYSTEM_USB_CLK_EN_S,
        );
        register(
            hw::SYSTEM_PERIP_CLK_EN1_REG,
            1 << hw::SYSTEM_USB_DEVICE_CLK_EN_S,
            0,
        );
        register(
            hw::SYSTEM_PERIP_RST_EN1_REG,
            1 << hw::SYSTEM_USB_DEVICE_RST_S,
            0,
        );
        register(
            hw::SYSTEM_PERIP_RST_EN1_REG,
            0,
            1 << hw::SYSTEM_USB_DEVICE_RST_S,
        );
        hw::periph_rcc_exit();
        register(
            hw::RTC_CNTL_USB_CONF_REG,
            0,
            1 << hw::RTC_CNTL_USB_PAD_ENABLE_S,
        );
        register(
            hw::USB_SERIAL_JTAG_CONF0_REG,
            0,
            1 << hw::USB_SERIAL_JTAG_PHY_SEL_S,
        );
        register(
            hw::RTC_CNTL_USB_CONF_REG,
            1 << hw::RTC_CNTL_SW_HW_USB_PHY_SEL_S,
            1 << hw::RTC_CNTL_SW_USB_PHY_SEL_S,
        );
        register(
            hw::USB_SERIAL_JTAG_CONF0_REG,
            1 << hw::USB_SERIAL_JTAG_USB_PAD_ENABLE_S,
            0,
        );
        // Leave room for the command's 250 ms drain and CPU restart within its
        // one-second deadline, even when the host never resets the controller.
        for _ in 0..500 {
            if (hw::USB_SERIAL_JTAG_INT_RAW_REG as *const u32).read_volatile()
                & hw::usb_serial_jtag_intr_t_USB_SERIAL_JTAG_INTR_BUS_RESET
                != 0
            {
                break;
            }
            hw::esp_rom_delay_us(1000);
        }
        (hw::RTC_CNTL_OPTION1_REG as *mut u32)
            .write_volatile(1 << hw::RTC_CNTL_FORCE_DOWNLOAD_BOOT_S);
        sys::esp_restart();
    }
}

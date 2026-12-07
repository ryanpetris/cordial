//! Raw bindings to the configured BTstack build.
//!
//! Event accessors call generated C wrappers around BTstack's inline functions.
//! Callers must check packet lengths before passing pointers to the accessors.

#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals)]

include!(concat!(env!("OUT_DIR"), "/btstack_sys.rs"));

const _: () = assert!(HCI_INCOMING_PRE_BUFFER_SIZE as usize <= crate::transport::INCOMING_HEADROOM);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_native_helpers() {
        let packet = [0x0e, 0x03, 0x01, 0x03, 0x0c];
        unsafe {
            assert_eq!(hci_event_packet_get_type(packet.as_ptr()), 0x0e);
            assert_eq!(
                hci_event_command_complete_get_command_opcode(packet.as_ptr()),
                0x0c03
            );
            assert_eq!(little_endian_read_16(packet.as_ptr(), 3), 0x0c03);
        }
    }
}

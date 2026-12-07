use super::*;

#[derive(Clone, Copy)]
pub(super) struct FilterUpdate {
    peer: Peer,
    opcode: sys::hci_opcode_t,
}
impl FilterUpdate {
    pub(super) fn from_command(opcode: sys::hci_opcode_t, bytes: &[u8]) -> Option<Self> {
        if !matches!(
            opcode,
            sys::HCI_OPCODE_HCI_LE_ADD_DEVICE_TO_WHITE_LIST
                | sys::HCI_OPCODE_HCI_LE_REMOVE_DEVICE_FROM_WHITE_LIST
        ) {
            return None;
        }
        let random = match *bytes.get(3)? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let mut address: [u8; 6] = bytes.get(4..10)?.try_into().ok()?;
        address.reverse();
        Some(Self {
            peer: peer(address, random),
            opcode,
        })
    }
    pub(super) fn opcode(self) -> sys::hci_opcode_t {
        self.opcode
    }
}

pub(super) struct FilterRepair {
    peer: Peer,
    phase: Phase,
    delay: u32,
}
impl FilterRepair {
    fn remove(&self) -> u8 {
        unsafe {
            sys::gap_whitelist_remove(
                u8::from(self.peer.random).into(),
                self.peer.address.as_ptr(),
            )
        }
    }
    fn due(&self, now: u64, wanted: bool, allow_wanted: bool) -> bool {
        if !wanted {
            return matches!(self.phase, Phase::RemoveAt(_) | Phase::Adding);
        }
        allow_wanted
            && matches!(self.phase, Phase::RemoveAt(until) | Phase::AddAt(until) if now >= until)
    }
}
#[derive(Clone, Copy)]
enum Phase {
    RemoveAt(u64),
    Removing,
    AddAt(u64),
    Adding,
}
impl Phase {
    fn in_flight(self) -> bool {
        matches!(self, Self::Removing | Self::Adding)
    }
}

impl Radio {
    pub(super) fn filter_reply(&mut self, update: FilterUpdate, status: u8, now: u64) {
        if !self.ready {
            return;
        }
        let peer = update.peer;
        let wanted = self.reconnect.contains(&peer);
        let position = self.filter_repairs.iter().position(|r| r.peer == peer);
        if update.opcode == sys::HCI_OPCODE_HCI_LE_REMOVE_DEVICE_FROM_WHITE_LIST {
            if let Some(i) = position {
                if wanted {
                    // The controller can report the entry absent. BTstack has already dropped it.
                    let r = &mut self.filter_repairs[i];
                    r.phase = Phase::AddAt(match r.phase {
                        Phase::RemoveAt(until) => until,
                        _ => now,
                    });
                } else {
                    self.filter_repairs.swap_remove(i);
                }
            }
            return;
        }
        if position.is_some_and(|i| matches!(self.filter_repairs[i].phase, Phase::Removing)) {
            return;
        }
        if status == 0 {
            if let Some(i) = position {
                if wanted {
                    self.filter_repairs.swap_remove(i);
                } else {
                    self.filter_repairs[i].phase = Phase::RemoveAt(now);
                }
            }
        } else {
            let r = if let Some(i) = position {
                &mut self.filter_repairs[i]
            } else {
                self.filter_repairs.push(FilterRepair {
                    peer,
                    phase: Phase::RemoveAt(now),
                    delay: 0,
                });
                self.filter_repairs.last_mut().unwrap()
            };
            // BTstack marks an entry installed when sending Add, before the controller replies.
            r.phase = Phase::RemoveAt(now + gap::backoff(&mut r.delay, 250));
        }
    }
    pub(super) fn filter_repair_due(&self, now: u64, allow_wanted: bool) -> bool {
        self.filter_repairs
            .iter()
            .any(|r| r.due(now, self.reconnect.contains(&r.peer), allow_wanted))
    }
    pub(super) fn repairing_filter(&self, peer: Peer) -> bool {
        self.filter_repairs.iter().any(|r| r.peer == peer)
    }
    // BTstack retains the automatic request across its own list-maintenance cancels.
    // Only mutate the list after Cordial's automatic attempt has ended.
    pub(super) fn repair_filter(&mut self, core: &Core, now: u64, allow_wanted: bool) -> bool {
        self.filter_repairs
            .retain(|r| !matches!(r.phase, Phase::AddAt(_)) || self.reconnect.contains(&r.peer));
        let Some(i) = self
            .filter_repairs
            .iter()
            .position(|r| r.phase.in_flight())
            .or_else(|| {
                self.filter_repairs
                    .iter()
                    .position(|r| r.due(now, self.reconnect.contains(&r.peer), allow_wanted))
            })
        else {
            return false;
        };
        let r = &mut self.filter_repairs[i];
        let wanted = self.reconnect.contains(&r.peer);
        if matches!(r.phase, Phase::Adding) && !wanted {
            let sent = core.filter_command.get().is_some_and(|u| {
                u.peer == r.peer && u.opcode == sys::HCI_OPCODE_HCI_LE_ADD_DEVICE_TO_WHITE_LIST
            });
            // GAP drops an unsent Add or schedules cleanup after an Add on the wire.
            if r.remove() == 0 && sent {
                r.phase = Phase::Removing;
            } else {
                self.filter_repairs.swap_remove(i);
            }
            return true;
        }
        // A target-list rebuild can already have a Remove on the wire.
        if r.phase.in_flight() || !unsafe { sys::hci_can_send_command_packet_now() } {
            return true;
        }
        if matches!(r.phase, Phase::RemoveAt(_)) && r.remove() == 0 {
            r.phase = Phase::Removing;
        } else if !wanted {
            self.filter_repairs.swap_remove(i);
        } else if unsafe {
            sys::gap_whitelist_add(u8::from(r.peer.random).into(), r.peer.address.as_ptr())
        } == 0
        {
            r.phase = Phase::Adding;
        } else {
            r.phase = Phase::AddAt(now + gap::backoff(&mut r.delay, 250));
        }
        true
    }
}

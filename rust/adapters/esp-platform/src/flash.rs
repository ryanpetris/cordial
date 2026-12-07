//! Flash bounds distinguish measured capacity from cached boot evidence.
#[derive(Clone, Copy)]
pub enum Driver {
    Generic,
    Gd,
    Mxic,
    Unknown,
}
pub fn cached_capacity(id: u32, driver: Driver) -> u32 {
    let mut density = id & 255;
    if id >> 24 != 0 || matches!(id >> 16, 0 | 255) || matches!(id & 65535, 0 | 65535) {
        return 0;
    }
    match driver {
        Driver::Generic if density > 0x19 => {
            // The generic driver skips hexadecimal A-F after density 0x19.
            if density < 0x20 {
                return 0;
            }
            density -= 6;
        }
        Driver::Mxic if density > 0x30 => density -= 0x20,
        Driver::Unknown => return 0,
        _ => {}
    }
    if (12..32).contains(&density) {
        1 << density
    } else {
        0
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidSize,
    Sdk(i32),
}
pub trait Probe {
    fn physical(&mut self) -> Result<u32, i32>;
    fn retryable(&self, error: i32) -> bool;
    fn delay(&mut self);
    fn read(&mut self) -> Result<(), i32>;
    fn addressing(&mut self) -> Result<(), i32>;
}
#[derive(Debug, PartialEq, Eq)]
pub struct Capacity {
    pub physical: u32,
    pub addressable: u32,
}
pub fn capacity(
    probe: &mut impl Probe,
    minimum: u32,
    boot: u32,
    cached: u32,
) -> Result<Capacity, Error> {
    let mut physical = 0;
    let mut measured = false;
    for attempt in 0..3 {
        match probe.physical() {
            Ok(size) => {
                physical = size;
                measured = true;
                break;
            }
            Err(error) if probe.retryable(error) => {
                if attempt < 2 {
                    probe.delay();
                }
            }
            Err(error) => return Err(Error::Sdk(error)),
        }
    }
    if !measured {
        probe.read().map_err(Error::Sdk)?;
    } else if physical == 0 || !physical.is_multiple_of(4096) {
        return Err(Error::InvalidSize);
    }
    // Missing measurements forbid growth. Cached boot evidence can preserve
    // access to an existing expanded filesystem without permitting growth.
    let addressable = minimum.max(boot).max(cached).max(physical);
    if !addressable.is_multiple_of(4096) {
        return Err(Error::InvalidSize);
    }
    if addressable > 16 * 1024 * 1024 {
        probe.addressing().map_err(Error::Sdk)?;
    }
    Ok(Capacity {
        physical,
        addressable,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Fake {
        physical: u32,
        failures: usize,
        error: i32,
        read_error: i32,
        caps_error: i32,
        probes: usize,
        reads: usize,
        delays: usize,
        checks: usize,
    }
    impl Probe for Fake {
        fn physical(&mut self) -> Result<u32, i32> {
            self.probes += 1;
            if self.probes <= self.failures {
                Err(self.error)
            } else {
                Ok(self.physical)
            }
        }
        fn retryable(&self, error: i32) -> bool {
            matches!(error, 4..=6)
        }
        fn delay(&mut self) {
            self.delays += 1;
        }
        fn read(&mut self) -> Result<(), i32> {
            self.reads += 1;
            if self.read_error == 0 {
                Ok(())
            } else {
                Err(self.read_error)
            }
        }
        fn addressing(&mut self) -> Result<(), i32> {
            self.checks += 1;
            if self.caps_error == 0 {
                Ok(())
            } else {
                Err(self.caps_error)
            }
        }
    }
    fn fake(physical: u32, failures: usize, error: i32) -> Fake {
        Fake {
            physical,
            failures,
            error,
            read_error: 0,
            caps_error: 0,
            probes: 0,
            reads: 0,
            delays: 0,
            checks: 0,
        }
    }
    #[test]
    fn capacity_retries_preserve_measurements_and_cached_bounds() {
        for minimum in [4 * 1024 * 1024, 8 * 1024 * 1024] {
            for mib in (minimum / 1048576..=64).step_by(4) {
                let physical = mib * 1048576;
                let mut p = fake(physical, 0, 0);
                assert_eq!(
                    capacity(&mut p, minimum, minimum, 0),
                    Ok(Capacity {
                        physical,
                        addressable: physical
                    })
                );
                assert_eq!((p.probes, p.reads, p.delays), (1, 0, 0));
            }
            for failures in 1..=3 {
                for error in 4..=6 {
                    let mut p = fake(64 * 1048576, failures, error);
                    let value = capacity(&mut p, minimum, minimum, 0).unwrap();
                    assert_eq!(p.probes, (failures + 1).min(3));
                    assert_eq!(p.delays, failures.min(2));
                    assert_eq!(p.reads, usize::from(failures == 3));
                    assert_eq!(value.physical, if failures == 3 { 0 } else { 64 * 1048576 });
                    assert_eq!(
                        value.addressable,
                        if failures == 3 { minimum } else { 64 * 1048576 }
                    );
                }
            }
            for physical in [minimum - 4096, 1048576, 2 * 1048576] {
                assert_eq!(
                    capacity(&mut fake(physical, 0, 0), minimum, 2 * minimum, 0),
                    Ok(Capacity {
                        physical,
                        addressable: 2 * minimum
                    })
                );
            }
            let mut p = fake(64 * 1048576, 3, 6);
            p.read_error = 99;
            assert_eq!(capacity(&mut p, minimum, minimum, 0), Err(Error::Sdk(99)));
            let mut p = fake(64 * 1048576, 3, 99);
            assert_eq!(capacity(&mut p, minimum, minimum, 0), Err(Error::Sdk(99)));
            assert_eq!((p.probes, p.delays, p.reads), (1, 0, 0));
            for physical in [0, minimum + 1] {
                assert_eq!(
                    capacity(&mut fake(physical, 0, 0), minimum, minimum, 0),
                    Err(Error::InvalidSize)
                );
            }
            let mut p = fake(32 * 1048576, 0, 0);
            p.caps_error = 6;
            assert_eq!(capacity(&mut p, minimum, minimum, 0), Err(Error::Sdk(6)));
            assert_eq!(p.checks, 1);
            let mut p = fake(64 * 1048576, 3, 6);
            assert_eq!(
                capacity(&mut p, minimum, minimum, 16 * 1048576),
                Ok(Capacity {
                    physical: 0,
                    addressable: 16 * 1048576
                })
            );
        }
    }
    #[test]
    fn cached_chip_density_matches_pinned_driver_decoders() {
        for (id, expected, driver) in [
            (0xef4017, 1 << 23, Driver::Generic),
            (0xef4019, 1 << 25, Driver::Generic),
            (0xef4020, 1 << 26, Driver::Generic),
            (0xc8401a, 1 << 26, Driver::Gd),
            (0xc24018, 1 << 24, Driver::Mxic),
            (0xc28038, 1 << 24, Driver::Mxic),
            (0xc8401f, 1 << 31, Driver::Gd),
            (0, 0, Driver::Generic),
            (0xffffff, 0, Driver::Generic),
            (0xef0000, 0, Driver::Generic),
            (0x004017, 0, Driver::Generic),
            (0xff4017, 0, Driver::Generic),
            (0x1ef4017, 0, Driver::Generic),
            (0xef401a, 0, Driver::Generic),
            (0xef400b, 0, Driver::Generic),
            (0xef4026, 0, Driver::Generic),
            (0xc84020, 0, Driver::Gd),
            (0xc24050, 0, Driver::Mxic),
            (0xef4018, 0, Driver::Unknown),
        ] {
            assert_eq!(cached_capacity(id, driver), expected);
        }
    }
}

"""Test platform flash capacity configuration and detection."""
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import firmware_config


class FlashCapacity(unittest.TestCase):
    def compile_run(self, source, headers, fixture):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name, text in headers.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text)
            main = root / "fixture.c"
            main.write_text(fixture)
            binary = root / "fixture"
            subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", str(root),
                            str(source), str(main), "-o", str(binary)], check=True)
            subprocess.run([binary], check=True)

    def test_esp_minimum_flash_configuration(self):
        for minimum in (4194304, 8388608):
            with self.subTest(minimum=minimum), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                raw = json.loads((ROOT / "boards/esp32s3.json").read_text())
                path = root / "config.json"
                path.write_text(json.dumps(raw | {"minimum_flash_bytes": minimum}))
                firmware_config.generate(firmware_config.load(path, "production"), root)
                generated = (root / "board.rs").read_text()
                value = int(re.search(r"MINIMUM_FLASH_BYTES: u32 = (\d+);", generated)[1])
                self.assertEqual(value, minimum)

    def test_pico_capacity_retry_timing(self):
        services = (ROOT / "platforms/pico/src/services.rs").read_text()
        detection = services[services.index("/// Detects the physical flash"):]
        fixture = r"""
use std::marker::PhantomData;
use std::sync::atomic::{AtomicUsize, Ordering};
static DELAYS: AtomicUsize = AtomicUsize::new(0);
mod embassy_time {
    pub struct Timer;
    impl Timer {
        pub async fn after_millis(ms: u64) {
            assert_eq!(ms, 10);
            super::DELAYS.fetch_add(1, super::Ordering::SeqCst);
        }
    }
}
mod embassy_rp {
    pub mod flash {
        #[derive(Debug, PartialEq)]
        pub enum Error { Other, OutOfBounds }
    }
}
trait Instance {}
trait Mode {}
impl Instance for () {}
impl Mode for () {}
struct Flash<'a, T, M, const N: usize> {
    replies: Vec<Result<u32, embassy_rp::flash::Error>>,
    calls: usize,
    marker: PhantomData<(&'a (), T, M)>,
}
impl<T, M, const N: usize> Flash<'_, T, M, N> {
    fn blocking_jedec_id(&mut self) -> Result<u32, embassy_rp::flash::Error> {
        self.calls += 1;
        self.replies.remove(0)
    }
}
fn main() {
    use embassy_rp::flash::Error::{Other, OutOfBounds};
    for (replies, expected, calls, delays) in [
        (vec![Ok(0xef4017)], Ok(Some(8 * 1048576)), 1, 0),
        (vec![Err(Other), Ok(0xef4017)], Ok(Some(8 * 1048576)), 2, 1),
        (vec![Ok(0), Err(Other), Ok(0xef4018)], Ok(Some(16 * 1048576)), 3, 2),
        (vec![Ok(0), Ok(0xffffff), Err(Other)], Ok(None), 3, 2),
        (vec![Ok(0xef4019)], Err(OutOfBounds), 1, 0),
        (vec![Ok(0xef4015)], Ok(Some(2 * 1048576)), 1, 0),
        (vec![Ok(0xef4014)], Ok(Some(1048576)), 1, 0),
        (vec![Ok(0xef4013)], Ok(Some(512 * 1024)), 1, 0),
        (vec![Ok(0xef4000), Ok(0xef4020), Ok(0xef40ff)], Ok(None), 3, 2),
    ] {
        DELAYS.store(0, Ordering::SeqCst);
        let mut flash = Flash::<(), (), {16 * 1048576}> {
            replies, calls: 0, marker: PhantomData,
        };
        {
            let mut future = std::pin::pin!(flash_capacity(&mut flash));
            let mut context = std::task::Context::from_waker(std::task::Waker::noop());
            assert_eq!(std::future::Future::poll(future.as_mut(), &mut context), std::task::Poll::Ready(expected));
        }
        assert_eq!(DELAYS.load(Ordering::SeqCst), delays);
        assert_eq!(flash.calls, calls);
    }
}
"""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "pico.rs"
            source.write_text(fixture + detection)
            binary = root / "pico"
            subprocess.run(["rustc", "--edition=2024", "--cfg", 'feature="rp2040"',
                            "-A", "private_bounds", "-A", "private_interfaces",
                            str(source), "-o", str(binary)], check=True)
            subprocess.run([binary], check=True)

    def test_pico_jedec_command_preserves_interrupt_state(self):
        self.compile_run(ROOT / "platforms/pico/c/flash.c", {
            "hardware/flash.h": "#include <stdint.h>\n#include <stddef.h>\n"
                                "void flash_do_cmd(const uint8_t *, uint8_t *, size_t);\n",
            "hardware/sync.h": "#include <stdint.h>\nuint32_t save_and_disable_interrupts(void);\n"
                               "void restore_interrupts(uint32_t);\n",
        }, """#include <stdint.h>
#include <stddef.h>
#include <assert.h>
static int disabled;
uint32_t save_and_disable_interrupts(void) { assert(!disabled); disabled = 1; return 42; }
void restore_interrupts(uint32_t state) { assert(disabled && state == 42); disabled = 0; }
void flash_do_cmd(const uint8_t *command, uint8_t *response, size_t count) {
    assert(disabled && count == 4 && command[0] == 0x9f);
    assert(command[1] == 0 && command[2] == 0 && command[3] == 0);
    response[0] = 0; response[1] = 0xef; response[2] = 0x40; response[3] = 0x18;
}
uint32_t cordial_flash_jedec_id(void);
int main(void) {
    assert(cordial_flash_jedec_id() == 0xef4018);
    assert(!disabled);
    return 0;
}
""")


if __name__ == "__main__":
    unittest.main()

use crate::{Store, now};
use cordial_ble_hid::Backend;
use cordial_core::model::errors::ErrorCode as Error;
use cordial_esp32s3::native::Native;

pub type Radio = Backend<Native>;
pub type Records = Store;
/// What the priority loop waits on for radio activity.
pub type Wake = ();
pub fn spawn(_: embassy_executor::Spawner) {}
pub fn new(store: Store) -> (Radio, Records, Wake) {
    (
        Backend::new(Native::new().expect("Bluetooth owner"), now).expect("Bluetooth events"),
        store,
        (),
    )
}
pub async fn changed(_: Wake) {
    cordial_esp32s3::native::changed().await;
}
pub async fn start(radio: &mut Radio, store: &mut Records, address: [u8; 6]) -> Result<(), Error> {
    let identity = cordial_core::identity::Identity::initialize(store, address, crate::random)
        .await
        .map_err(|_| Error::StorageFailed)?;
    cordial_esp32s3::ble::identity(identity.0[40..].try_into().unwrap());
    radio.start()
}

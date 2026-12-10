use crate::{Store, fatal, now};
use cordial_btstack::{
    combined::{Backend, State},
    storage::Handle,
    transport::Io,
};
use cordial_core::model::errors::ErrorCode as Error;
use cordial_esp32s3::controller;

static IO: Io = Io::new();
pub type Radio = Backend;
pub type Records = Handle<'static, Store>;
/// What the priority loop waits on for radio activity.
pub type Wake = &'static State;
#[embassy_executor::task]
async fn transport() {
    controller::run(&IO).await;
}
pub fn spawn(spawner: embassy_executor::Spawner) {
    spawner.spawn(transport().unwrap());
}
pub fn new(store: Store) -> (Radio, Records, Wake) {
    let state = Box::leak(Box::new(State::new(&IO, now, fatal)));
    (
        unsafe { Backend::new(state, None) },
        state.storage().handle(store),
        state,
    )
}
pub async fn changed(wake: Wake) {
    wake.poll();
    wake.changed().await;
}
pub async fn start(radio: &mut Radio, store: &mut Records, address: [u8; 6]) -> Result<(), Error> {
    store
        .initialize_identity(address, crate::random)
        .await
        .map_err(|_| Error::StorageFailed)?;
    controller::initialize(&IO).map_err(|_| Error::RadioUnavailable)?;
    radio.start(None)
}

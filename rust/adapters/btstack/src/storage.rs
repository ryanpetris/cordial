//! BTstack reads its identity roots through synchronous TLV callbacks.
use alloc::vec::Vec;
use cordial_core::{
    identity::Identity,
    storage::{Error, RecordKey, RecordStore},
};
use core::{
    cell::OnceCell,
    ffi::{c_int, c_void},
};
#[repr(C)]
pub struct Tlv {
    pub get: unsafe extern "C" fn(*mut c_void, u32, *mut u8, u32) -> c_int,
    pub store: unsafe extern "C" fn(*mut c_void, u32, *const u8, u32) -> c_int,
    pub delete: unsafe extern "C" fn(*mut c_void, u32),
}

/// The first native storage fault blocks ordinary records until the next boot.
#[derive(Default)]
pub struct Storage {
    roots: OnceCell<[u8; 32]>,
    error: OnceCell<Error>,
}

/// The application owns the record store and shares the native fault latch.
pub struct Handle<'a, S> {
    native: &'a Storage,
    store: S,
}

impl Storage {
    pub const API: Tlv = Tlv {
        get: Self::get,
        store: Self::save,
        delete: Self::remove,
    };
    pub fn handle<S>(&self, store: S) -> Handle<'_, S> {
        Handle {
            native: self,
            store,
        }
    }
    pub fn context(&self) -> *mut c_void {
        core::ptr::from_ref(self).cast_mut().cast()
    }
    pub fn error(&self) -> Option<Error> {
        self.error.get().copied()
    }
    fn check(&self) -> Result<(), Error> {
        self.error().map_or(Ok(()), Err)
    }
    fn fault(&self, error: Error) -> Error {
        *self.error.get_or_init(|| error)
    }
    pub(crate) fn roots(&self) -> Result<&[u8; 32], Error> {
        self.roots.get().ok_or_else(|| self.fault(Error::Corrupt))
    }
    // These pointers are registered together with context() by the adapter and
    // remain valid until the vendor host has stopped. C supplies valid buffers.
    unsafe extern "C" fn get(context: *mut c_void, tag: u32, buffer: *mut u8, size: u32) -> c_int {
        let this = unsafe { &*context.cast::<Self>() };
        if !buffer.is_null() {
            // Some native consumers inspect their destination despite a missing
            // record. Failed and short reads must leave initialized bytes.
            unsafe {
                core::ptr::write_bytes(buffer, 0, size as usize);
            }
        }
        let Ok(roots) = this.roots() else {
            return 0;
        };
        let offset = match tag {
            0x534d4952 => 0,
            0x534d4552 => 16,
            _ => return 0,
        };
        if buffer.is_null() {
            return 16;
        }
        let n = (size as usize).min(16);
        unsafe {
            core::ptr::copy_nonoverlapping(roots[offset..].as_ptr(), buffer, n);
        }
        n as c_int
    }

    unsafe extern "C" fn save(
        context: *mut c_void,
        _tag: u32,
        data: *const u8,
        size: u32,
    ) -> c_int {
        let this = unsafe { &*context.cast::<Self>() };
        if size != 0 && data.is_null() {
            this.fault(Error::TooLarge);
            return -1;
        }
        // Initialization must provide roots before starting the stack. Missing
        // or unreadable roots fail closed instead of generating a second identity.
        this.fault(Error::Corrupt);
        -1
    }
    unsafe extern "C" fn remove(context: *mut c_void, _tag: u32) {
        let this = unsafe { &*context.cast::<Self>() };
        this.fault(Error::Corrupt);
    }
}

impl<S: RecordStore> Handle<'_, S> {
    pub async fn initialize_identity(
        &mut self,
        address: [u8; 6],
        random: impl FnMut() -> u64,
    ) -> Result<(), Error> {
        let identity = Identity::initialize(self, address, random)
            .await
            .map_err(|error| self.native.fault(error))?;
        let roots = identity.0[8..40].try_into().unwrap();
        let _ = self.native.roots.set(roots);
        Ok(())
    }

    fn records(&mut self) -> Result<&mut S, Error> {
        self.native.check()?;
        Ok(&mut self.store)
    }
}

impl<S: RecordStore> RecordStore for Handle<'_, S> {
    // Development file commands remain available after a native storage fault.
    async fn generation(&mut self) -> Result<u64, Error> {
        self.store.generation().await
    }
    async fn file_entry(
        &mut self,
        path: &str,
        index: usize,
    ) -> Result<Option<cordial_core::storage::FileEntry>, Error> {
        self.store.file_entry(path, index).await
    }
    async fn file_read(
        &mut self,
        path: &str,
        offset: u32,
        bytes: &mut [u8],
    ) -> Result<usize, Error> {
        self.store.file_read(path, offset, bytes).await
    }
    async fn file_size(&mut self, path: &str) -> Result<Option<usize>, Error> {
        self.store.file_size(path).await
    }
    async fn file_write(&mut self, path: &str, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.store.file_write(path, offset, data).await
    }
    async fn file_move(&mut self, source: &str, destination: &str) -> Result<(), Error> {
        self.store.file_move(source, destination).await
    }
    async fn file_delete(&mut self, path: &str) -> Result<(), Error> {
        self.store.file_delete(path).await
    }
    async fn next_key(&mut self, after: Option<RecordKey>) -> Result<Option<RecordKey>, Error> {
        self.records()?.next_key(after).await
    }
    async fn record_ids(&mut self, kind: u8, after: u64, limit: usize) -> Result<Vec<u64>, Error> {
        self.records()?.record_ids(kind, after, limit).await
    }
    async fn keys(&mut self) -> Result<Vec<RecordKey>, Error> {
        self.records()?.keys().await
    }
    async fn available(&mut self) -> Result<usize, Error> {
        self.records()?.available().await
    }

    async fn load_owned(&mut self, key: RecordKey) -> Result<Option<Vec<u8>>, Error> {
        self.records()?.load_owned(key).await
    }
    async fn load(&mut self, key: RecordKey, value: &mut [u8]) -> Result<Option<usize>, Error> {
        self.records()?.load(key, value).await
    }
    async fn read_parts(
        &mut self,
        key: RecordKey,
        f: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Result<bool, Error> {
        self.records()?.read_parts(key, f).await
    }
    async fn save(&mut self, key: RecordKey, value: &[u8]) -> Result<(), Error> {
        self.records()?.save(key, value).await
    }
    async fn remove(&mut self, key: RecordKey) -> Result<(), Error> {
        self.records()?.remove(key).await
    }
}

#[cfg(test)]
mod tests;

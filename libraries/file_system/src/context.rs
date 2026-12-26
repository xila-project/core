use core::any::Any;

use alloc::boxed::Box;
use portable_atomic_util::Arc;

type AnyData = dyn Any + Send + Sync;

enum Data {
    Empty,
    Private(Box<AnyData>),
    Shared(Arc<AnyData>),
}

/// The state that one opening of a file or a device keeps between its operations.
///
/// The data is private or shared. Private data has one owner, which can change it. Shared data
/// ([`Context::new_shared`]) is read-only here, and a readiness probe can look at it while
/// another task uses the file. Use it for a device whose readiness depends on the opening.
pub struct Context {
    data: Data,
}

impl Context {
    pub fn new<T: 'static + Send + Sync>(private_data: Option<T>) -> Self {
        Self {
            data: private_data.map_or(Data::Empty, |data| Data::Private(Box::new(data))),
        }
    }

    pub fn new_empty() -> Self {
        Self { data: Data::Empty }
    }

    /// Keep data that [`Context::share`] can give to other contexts.
    pub fn new_shared<T: 'static + Send + Sync>(data: T) -> Self {
        let data: Box<AnyData> = Box::new(data);
        Self {
            data: Data::Shared(Arc::from(data)),
        }
    }

    /// Return a context with the same shared data. It is empty when this context has private
    /// data or no data.
    ///
    /// The device does not see this call. The new context does not count as an opening, and it
    /// stays valid after the device closed this one.
    pub fn share(&self) -> Self {
        Self {
            data: match &self.data {
                Data::Shared(data) => Data::Shared(data.clone()),
                Data::Empty | Data::Private(_) => Data::Empty,
            },
        }
    }

    pub fn get_private_data(&mut self) -> Option<&mut Box<AnyData>> {
        match &mut self.data {
            Data::Private(data) => Some(data),
            Data::Empty | Data::Shared(_) => None,
        }
    }

    pub fn get_private_data_mutable_of_type<T: 'static>(&mut self) -> Option<&mut T> {
        self.get_private_data()?.downcast_mut::<T>()
    }

    pub fn get_private_data_of_type<T: 'static>(&self) -> Option<&T> {
        match &self.data {
            Data::Private(data) => data.downcast_ref::<T>(),
            Data::Empty | Data::Shared(_) => None,
        }
    }

    pub fn get_shared_data_of_type<T: 'static>(&self) -> Option<&T> {
        match &self.data {
            Data::Shared(data) => data.downcast_ref::<T>(),
            Data::Empty | Data::Private(_) => None,
        }
    }

    pub fn take_private_data(&mut self) -> Option<Box<AnyData>> {
        match core::mem::replace(&mut self.data, Data::Empty) {
            Data::Private(data) => Some(data),
            other => {
                self.data = other;
                None
            }
        }
    }

    pub fn take_private_data_of_type<T: 'static>(&mut self) -> Option<Box<T>> {
        self.get_private_data_of_type::<T>()?;
        self.take_private_data()?.downcast::<T>().ok()
    }

    /// Remove the shared data from this context. Other contexts can still have it.
    pub fn take_shared_data_of_type<T: 'static + Send + Sync>(&mut self) -> Option<Arc<T>> {
        self.get_shared_data_of_type::<T>()?;
        match core::mem::replace(&mut self.data, Data::Empty) {
            Data::Shared(data) => data.downcast::<T>().ok(),
            Data::Empty | Data::Private(_) => None,
        }
    }

    pub fn set_private_data(&mut self, data: Box<AnyData>) {
        self.data = Data::Private(data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shared_data_reaches_another_context() {
        let mut private = Context::new(Some(1_u32));
        assert!(private.share().get_private_data_of_type::<u32>().is_none());
        assert!(private.get_shared_data_of_type::<u32>().is_none());
        assert!(private.take_shared_data_of_type::<u32>().is_none());
        assert_eq!(
            private.take_private_data_of_type::<u32>().as_deref(),
            Some(&1)
        );

        let mut shared = Context::new_shared(2_u32);
        let probe = shared.share();
        assert!(shared.get_private_data().is_none());
        assert!(shared.take_private_data().is_none());
        assert!(shared.take_shared_data_of_type::<u8>().is_none());
        assert_eq!(
            shared.take_shared_data_of_type::<u32>().as_deref(),
            Some(&2)
        );
        assert!(shared.get_shared_data_of_type::<u32>().is_none());
        assert_eq!(probe.get_shared_data_of_type::<u32>(), Some(&2));
    }
}

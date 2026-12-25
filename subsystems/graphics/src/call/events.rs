use crate::{Event, input::Key};

/// Encode event record version 1 into the caller's validated output.
pub(super) fn encode(bytes: &mut [u8], event: &Event, target: u32) {
    let flags = u8::from(target != 0)
        | (u8::from(event.key().is_some()) << 1)
        | (u8::from(event.pointer().is_some()) << 2);
    let key = match event.key() {
        Some(Key::Character(character)) => 0x100 | u32::from(character),
        Some(key) => u32::from(key),
        None => 0,
    };
    bytes[..4].copy_from_slice(&[32, 0, 1, flags]);
    bytes[4..8].copy_from_slice(&(event.code as u32).to_le_bytes());
    bytes[8..12].copy_from_slice(&target.to_le_bytes());
    bytes[12..16].copy_from_slice(&key.to_le_bytes());
    let point = event.pointer().unwrap_or([0; 4]);
    let (fields, _) = bytes[16..].as_chunks_mut::<4>();
    for (field, value) in fields.iter_mut().zip(point) {
        *field = value.to_le_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EventKind;

    #[test]
    fn version_one_encodes_key_and_pointer_bytes() {
        let mut event = Event::new(EventKind::Pressed, core::ptr::null_mut(), None);
        event.set_pointer([-2, 3, 290, 40]);
        let mut bytes = [0xff; 32];
        encode(&mut bytes, &event, 0x1234_5678);
        assert_eq!(
            bytes,
            [
                32, 0, 1, 5, 1, 0, 0, 0, 0x78, 0x56, 0x34, 0x12, 0, 0, 0, 0, 0xfe, 0xff, 0xff,
                0xff, 3, 0, 0, 0, 34, 1, 0, 0, 40, 0, 0, 0,
            ]
        );
        let event = Event::new(
            EventKind::Key,
            core::ptr::null_mut(),
            Some(Key::Character(0xff)),
        );
        encode(&mut bytes, &event, 0);
        assert_eq!(
            bytes,
            [
                32, 0, 1, 2, 21, 0, 0, 0, 0, 0, 0, 0, 0xff, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0,
            ]
        );
        let event = Event::new(EventKind::Key, core::ptr::null_mut(), Some(Key::Right));
        encode(&mut bytes, &event, 0);
        assert_eq!(
            bytes,
            [
                32, 0, 1, 2, 21, 0, 0, 0, 0, 0, 0, 0, 19, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0,
            ]
        );
    }
}

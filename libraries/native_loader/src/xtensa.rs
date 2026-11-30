//! Xtensa ELF configuration notes.

use crate::{
    Error,
    elf::{subrange, u32_at},
};

pub(crate) fn check(
    image: &[u8],
    sections: &[u8],
    names_index: u16,
    configuration: [u8; 2],
) -> Result<(), Error> {
    let (sections, _) = sections.as_chunks::<40>();
    if sections.is_empty() || names_index == 0 {
        return Err(Error::MissingXtensaInfo);
    }
    let data = |section: &[u8; 40]| {
        subrange(
            image,
            u32_at(section, 16) as usize,
            u32_at(section, 20) as usize,
        )
        .ok_or(Error::InvalidXtensaInfo)
    };
    let names_index = if names_index == u16::MAX {
        u32_at(&sections[0], 24) as usize // The null section's sh_link holds the extended index.
    } else {
        usize::from(names_index)
    };
    let names = sections.get(names_index).ok_or(Error::InvalidXtensaInfo)?;
    if u32_at(names, 4) != 3 {
        return Err(Error::InvalidXtensaInfo);
    }
    let names = data(names)?;
    let mut info = None;
    for section in &sections[1..] {
        let offset = u32_at(section, 0) as usize;
        if !names
            .get(offset..)
            .is_some_and(|name| name.starts_with(b".xtensa.info\0"))
        {
            continue;
        }
        if info.replace(section).is_some() || u32_at(section, 4) != 7 {
            return Err(Error::InvalidXtensaInfo);
        }
    }
    let info = info.ok_or(Error::MissingXtensaInfo)?;
    check_note(data(info)?, configuration)
}

fn check_note(note: &[u8], configuration: [u8; 2]) -> Result<(), Error> {
    // One note of type 1. The descriptor includes its zero padding.
    let fields = note
        .strip_prefix(b"\x0c\0\0\0\x20\0\0\0\x01\0\0\0Xtensa_Info\0USE_ABSOLUTE_LITERALS=")
        .ok_or(Error::InvalidXtensaInfo)?;
    let [
        literals @ b'0'..=b'9',
        b'\n',
        b'A',
        b'B',
        b'I',
        b'=',
        abi @ b'0'..=b'9',
        b'\n',
        0,
        0,
    ] = fields
    else {
        return Err(Error::InvalidXtensaInfo);
    };
    if [*abi, *literals] != configuration {
        return Err(Error::IncompatibleXtensaConfiguration);
    }
    Ok(())
}

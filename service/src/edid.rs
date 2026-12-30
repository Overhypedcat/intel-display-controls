//! Who made a monitor, read from the data block every monitor sends.

#[derive(Debug, PartialEq)]
pub struct Identity {
    /// Empty when the block does not tell monitors apart.
    pub id: String,
    pub name: String,
    /// False when all monitors of this model have the same id.
    pub has_serial: bool,
}

/// What makers write into the number when they do not count.
const PLACEHOLDERS: [u32; 3] = [0, 0x0101_0101, u32::MAX];

pub fn read(edid: &[u8]) -> Option<Identity> {
    if edid.len() < 128 || edid[..8] != [0, 255, 255, 255, 255, 255, 255, 0] {
        return None;
    }
    let packed = u16::from_be_bytes([edid[8], edid[9]]);
    let maker: String = [10, 5, 0]
        .iter()
        .map(|shift| char::from(b'@' + (packed >> shift & 31) as u8))
        .filter(char::is_ascii_uppercase)
        .collect();
    let model = u16::from_le_bytes([edid[10], edid[11]]);
    let number = u32::from_le_bytes([edid[12], edid[13], edid[14], edid[15]]);

    let text = |tag: u8| {
        edid[54..126].chunks(18).find(|d| d[..3] == [0, 0, 0] && d[3] == tag).map(|d| {
            let end = d[5..].iter().position(|b| *b == b'\n').unwrap_or(13);
            let letters = d[5..5 + end].iter().filter(|b| (32..127).contains(*b));
            letters.map(|b| char::from(*b)).collect::<String>().trim().to_owned()
        })
    };
    let written = text(0xff).filter(|s| !s.is_empty());
    let has_serial = written.is_some() || !PLACEHOLDERS.contains(&number);
    let serial = written.unwrap_or_else(|| format!("{number:08x}"));
    let name = text(0xfc).filter(|s| !s.is_empty()).unwrap_or_else(|| maker.clone());
    let id = if maker.len() == 3 { format!("{maker}-{model:04x}-{serial}") } else { String::new() };
    Some(Identity { id, name, has_serial })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> Vec<u8> {
        let mut e = vec![0u8; 128];
        e[1..7].fill(255);
        // "LGD", model 0x0739
        e[8..12].copy_from_slice(&[0x30, 0xe4, 0x39, 0x07]);
        e
    }

    #[test]
    fn reads_maker_model_and_numeric_serial() {
        let mut e = block();
        e[12] = 7;
        let i = read(&e).unwrap();
        assert_eq!((i.id.as_str(), i.name.as_str()), ("LGD-0739-00000007", "LGD"));
    }

    #[test]
    fn prefers_the_written_name_and_serial() {
        let mut e = block();
        e[72..90].copy_from_slice(b"\0\0\0\xfc\0DELL U2720Q\n ");
        e[90..108].copy_from_slice(b"\0\0\0\xff\0ABC123\n      ");
        let i = read(&e).unwrap();
        assert_eq!((i.id.as_str(), i.name.as_str()), ("LGD-0739-ABC123", "DELL U2720Q"));
    }

    #[test]
    fn knows_when_there_is_no_serial() {
        let mut e = block();
        assert!(!read(&e).unwrap().has_serial);
        e[12..16].fill(1);
        assert!(!read(&e).unwrap().has_serial);
        e[12] = 9;
        assert!(read(&e).unwrap().has_serial);
    }

    #[test]
    fn refuses_what_is_not_an_edid() {
        assert_eq!(read(&[]), None);
        assert_eq!(read(&[1; 128]), None);
    }
}

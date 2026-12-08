//! Check standalone Huffman-coded DCT frame, table and scan structure (ITU T.81 Annex B).
use super::{byte, take};

fn be16(data: &[u8]) -> usize {
    usize::from(u16::from_be_bytes(*data.first_chunk().unwrap()))
}
#[derive(Default)]
struct Tables {
    quant: u8,
    wide_quant: u8,
    huffman: [u8; 2],
}
impl Tables {
    fn quant(&mut self, mut data: &[u8]) -> Option<()> {
        if data.is_empty() {
            return None;
        }
        while !data.is_empty() {
            let info = byte(&mut data)?;
            let id = info & 15;
            let precision = info >> 4;
            if id > 3 || precision > 1 {
                return None;
            }
            let stride = usize::from(precision) + 1;
            if take(&mut data, 64 * stride)?
                .chunks_exact(stride)
                .any(|n| n.iter().all(|&x| x == 0))
            {
                return None;
            }
            self.quant |= 1 << id;
            self.wide_quant = (self.wide_quant & !(1 << id)) | (precision << id);
        }
        Some(())
    }
    fn huffman(&mut self, mut data: &[u8]) -> Option<()> {
        if data.is_empty() {
            return None;
        }
        while !data.is_empty() {
            let info = byte(&mut data)?;
            let id = info & 15;
            let class = info >> 4;
            if id > 3 || class > 1 {
                return None;
            }
            let mut slots = 1u32;
            let mut total = 0;
            for &count in take(&mut data, 16)? {
                slots = (2 * slots).checked_sub(u32::from(count))?;
                total += usize::from(count);
            }
            if slots == 0 || total == 0 || total > 256 {
                return None;
            }
            let symbols = take(&mut data, total)?;
            if class == 0 && symbols.iter().any(|&s| s > 11) {
                return None;
            }
            self.huffman[class as usize] |= 1 << id;
        }
        Some(())
    }
}
struct Frame<'a> {
    components: &'a [u8],
    progressive: bool,
    // Latest successive-approximation level for each component and frequency.
    levels: [[u8; 64]; 4],
}
impl<'a> Frame<'a> {
    fn read(data: &'a [u8], progressive: bool) -> Option<Self> {
        let (head, components) = data.split_at_checked(6)?;
        let n = usize::from(head[5]);
        if head[0] != 8
            || be16(&head[1..]) == 0
            || be16(&head[3..]) == 0
            || !(1..=4).contains(&n)
            || components.len() != 3 * n
        {
            return None;
        }
        for (i, c) in components.chunks_exact(3).enumerate() {
            if c[2] > 3
                || !(1..=4).contains(&(c[1] >> 4))
                || !(1..=4).contains(&(c[1] & 15))
                || components[..3 * i]
                    .chunks_exact(3)
                    .any(|prev| prev[0] == c[0])
            {
                return None;
            }
        }
        Some(Self {
            components,
            progressive,
            levels: [[255; 64]; 4],
        })
    }
    fn scan(&mut self, data: &[u8], tables: &Tables) -> Option<()> {
        let (&n, data) = data.split_first()?;
        let n = usize::from(n);
        if n == 0 || n > 4 || data.len() != 2 * n + 3 {
            return None;
        }
        let (components, params) = data.split_at(2 * n);
        let (start, end, ah, al) = (params[0], params[1], params[2] >> 4, params[2] & 15);
        if start > end
            || end > 63
            || (!self.progressive && params != [0, 63, 0])
            || al > 13
            || (ah != 0 && ah != al + 1)
            || (self.progressive && ((start == 0 && end != 0) || (start != 0 && n != 1)))
        {
            return None;
        }
        for c in components.chunks_exact(2) {
            let i = self.components.chunks_exact(3).position(|f| f[0] == c[0])?;
            let quant = self.components[i * 3 + 2];
            let dc = c[1] >> 4;
            let ac = c[1] & 15;
            if dc > 3
                || ac > 3
                || tables.quant & (1 << quant) == 0
                || (!self.progressive
                    && (tables.wide_quant & (1 << quant) != 0 || dc > 1 || ac > 1))
                || (start == 0 && ah == 0 && tables.huffman[0] & (1 << dc) == 0)
                || (end > 0 && tables.huffman[1] & (1 << ac) == 0)
            {
                return None;
            }
            for level in &mut self.levels[i][usize::from(start)..=usize::from(end)] {
                if *level != if ah == 0 { 255 } else { ah } {
                    return None;
                }
                *level = al;
            }
        }
        Some(())
    }
}
// Locate the actual marker after entropy-coded bytes; FF00 and restart markers belong
// to the scan, while bytes in length-prefixed segments never enter this function.
fn end_of_scan(mut input: &[u8], restart: bool) -> Option<&[u8]> {
    let mut has_data = false;
    let mut next_restart = 0;
    loop {
        let n = input.iter().position(|&b| b == 0xff)?;
        has_data |= n > 0;
        let marker = &input[n..];
        input = marker;
        while input.first() == Some(&0xff) {
            input = &input[1..];
        }
        match byte(&mut input)? {
            0 => has_data = true,
            k @ 0xd0..=0xd7 if restart && has_data && k == 0xd0 + next_restart => {
                has_data = false;
                next_restart = (next_restart + 1) % 8;
            }
            _ => return has_data.then_some(marker),
        }
    }
}
pub(super) fn check(mut input: &[u8]) -> Option<()> {
    let mut frame = None;
    let mut tables = Tables::default();
    let mut restart = false;
    loop {
        if byte(&mut input)? != 0xff {
            return None;
        }
        while input.first() == Some(&0xff) {
            input = &input[1..];
        }
        let marker = byte(&mut input)?;
        if marker == 0xd9 {
            let frame: Frame = frame?;
            // Every frame component must have at least its initial DC scan.
            return (input.is_empty()
                && frame.levels[..frame.components.len() / 3]
                    .iter()
                    .all(|c| c[0] != 255))
            .then_some(());
        }
        let length = be16(take(&mut input, 2)?).checked_sub(2)?;
        let data = take(&mut input, length)?;
        match marker {
            0xc0 | 0xc2 if frame.is_none() => frame = Some(Frame::read(data, marker == 0xc2)?),
            0xdb => tables.quant(data)?,
            0xc4 => tables.huffman(data)?,
            0xdd if data.len() == 2 => restart = be16(data) > 0,
            0xda => {
                frame.as_mut()?.scan(data, &tables)?;
                input = end_of_scan(input, restart)?;
            }
            0xe0..=0xef | 0xfe => (),
            _ => return None,
        }
    }
}

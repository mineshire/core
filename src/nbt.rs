use std::collections::HashMap;
use std::io::Read;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Bytes(Vec<i8>),
    Text(String),
    List(Vec<Tag>),
    Compound(HashMap<String, Tag>),
    Ints(Vec<i32>),
    Longs(Vec<i64>),
}

const MAX_DEPTH: usize = 64;

const MAX_TAGS: usize = 2_000_000;

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    left: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|end| *end <= self.data.len()).ok_or("The file ended too early.")?;
        let slice = &self.data[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn i8(&mut self) -> Result<i8, String> {
        Ok(self.take(1)?[0] as i8)
    }

    fn i16(&mut self) -> Result<i16, String> {
        Ok(i16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn text(&mut self) -> Result<String, String> {
        let len = self.i16()? as u16 as usize;
        Ok(String::from_utf8_lossy(self.take(len)?).into_owned())
    }

    fn count(&mut self) -> Result<usize, String> {
        let n = self.i32()?;
        if n < 0 || n as usize > self.data.len() {
            return Err("The file is damaged.".into());
        }
        Ok(n as usize)
    }

    fn payload(&mut self, kind: u8, depth: usize) -> Result<Tag, String> {
        if depth > MAX_DEPTH {
            return Err("The file is nested too deeply.".into());
        }
        self.left = self.left.checked_sub(1).ok_or("The file holds too much to read here.")?;
        Ok(match kind {
            1 => Tag::Byte(self.i8()?),
            2 => Tag::Short(self.i16()?),
            3 => Tag::Int(self.i32()?),
            4 => Tag::Long(self.i64()?),
            5 => Tag::Float(f32::from_bits(self.i32()? as u32)),
            6 => Tag::Double(f64::from_bits(self.i64()? as u64)),
            7 => {
                let n = self.count()?;
                Tag::Bytes(self.take(n)?.iter().map(|b| *b as i8).collect())
            }
            8 => Tag::Text(self.text()?),
            9 => {
                let item = self.i8()? as u8;
                let n = self.count()?;
                let mut list = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    list.push(self.payload(item, depth + 1)?);
                }
                Tag::List(list)
            }
            10 => {
                let mut map = HashMap::new();
                loop {
                    let kind = self.i8()? as u8;
                    if kind == 0 {
                        break;
                    }
                    let name = self.text()?;
                    map.insert(name, self.payload(kind, depth + 1)?);
                }
                Tag::Compound(map)
            }
            11 => {
                let n = self.count()?;
                Tag::Ints((0..n).map(|_| self.i32()).collect::<Result<_, _>>()?)
            }
            12 => {
                let n = self.count()?;
                Tag::Longs((0..n).map(|_| self.i64()).collect::<Result<_, _>>()?)
            }
            _ => return Err("The file has a part this reader doesn’t know.".into()),
        })
    }
}

pub fn read_gzip(bytes: &[u8]) -> Result<HashMap<String, Tag>, String> {
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(64 * 1024 * 1024)
        .read_to_end(&mut raw)
        .map_err(|_| "The file couldn’t be unpacked.".to_string())?;
    read_raw(&raw)
}

pub fn read_raw(raw: &[u8]) -> Result<HashMap<String, Tag>, String> {
    let mut reader = Reader { data: raw, at: 0, left: MAX_TAGS };
    if reader.i8()? as u8 != 10 {
        return Err("The file isn’t player data.".into());
    }
    reader.text()?;
    match reader.payload(10, 0)? {
        Tag::Compound(map) => Ok(map),
        _ => Err("The file isn’t player data.".into()),
    }
}

fn kind_of(tag: &Tag) -> u8 {
    match tag {
        Tag::Byte(_) => 1,
        Tag::Short(_) => 2,
        Tag::Int(_) => 3,
        Tag::Long(_) => 4,
        Tag::Float(_) => 5,
        Tag::Double(_) => 6,
        Tag::Bytes(_) => 7,
        Tag::Text(_) => 8,
        Tag::List(_) => 9,
        Tag::Compound(_) => 10,
        Tag::Ints(_) => 11,
        Tag::Longs(_) => 12,
    }
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    let bytes = text.as_bytes();
    out.extend((bytes.len().min(u16::MAX as usize) as u16).to_be_bytes());
    out.extend(&bytes[..bytes.len().min(u16::MAX as usize)]);
}

fn put_payload(out: &mut Vec<u8>, tag: &Tag) {
    match tag {
        Tag::Byte(v) => out.push(*v as u8),
        Tag::Short(v) => out.extend(v.to_be_bytes()),
        Tag::Int(v) => out.extend(v.to_be_bytes()),
        Tag::Long(v) => out.extend(v.to_be_bytes()),
        Tag::Float(v) => out.extend(v.to_bits().to_be_bytes()),
        Tag::Double(v) => out.extend(v.to_bits().to_be_bytes()),
        Tag::Bytes(v) => {
            out.extend((v.len() as i32).to_be_bytes());
            out.extend(v.iter().map(|b| *b as u8));
        }
        Tag::Text(v) => put_text(out, v),
        Tag::List(items) => {
            out.push(items.first().map(kind_of).unwrap_or(0));
            out.extend((items.len() as i32).to_be_bytes());
            for item in items {
                put_payload(out, item);
            }
        }
        Tag::Compound(map) => {
            let mut names: Vec<_> = map.keys().collect();
            names.sort();
            for name in names {
                let value = &map[name];
                out.push(kind_of(value));
                put_text(out, name);
                put_payload(out, value);
            }
            out.push(0);
        }
        Tag::Ints(v) => {
            out.extend((v.len() as i32).to_be_bytes());
            for n in v {
                out.extend(n.to_be_bytes());
            }
        }
        Tag::Longs(v) => {
            out.extend((v.len() as i32).to_be_bytes());
            for n in v {
                out.extend(n.to_be_bytes());
            }
        }
    }
}

pub fn write_raw(map: &HashMap<String, Tag>) -> Vec<u8> {
    let mut out = vec![10];
    put_text(&mut out, "");
    put_payload(&mut out, &Tag::Compound(map.clone()));
    out
}

impl Tag {
    pub fn get(&self, key: &str) -> Option<&Tag> {
        match self {
            Tag::Compound(map) => map.get(key),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            Tag::Byte(v) => Some(*v as i64),
            Tag::Short(v) => Some(*v as i64),
            Tag::Int(v) => Some(*v as i64),
            Tag::Long(v) => Some(*v),
            _ => None,
        }
    }

    pub fn float(&self) -> Option<f64> {
        match self {
            Tag::Float(v) => Some(*v as f64),
            Tag::Double(v) => Some(*v),
            other => other.int().map(|v| v as f64),
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Tag::Text(s) => Some(s),
            _ => None,
        }
    }

    pub fn list(&self) -> Option<&[Tag]> {
        match self {
            Tag::List(items) => Some(items),
            _ => None,
        }
    }
}

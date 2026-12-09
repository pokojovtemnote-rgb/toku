use std::io::{self, Read};

const HEADER_LIMIT: u64 = 128 << 20;
const ARRAY_LIMIT: u64 = 4_194_304;
const STRING_LIMIT: u64 = 16 << 20;

pub(super) fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(super) struct Reader<R> {
    stream: R,
    pub offset: u64,
}

impl<R: Read> Reader<R> {
    pub fn new(stream: R) -> Self {
        Self { stream, offset: 0 }
    }

    fn reserve(&mut self, len: u64) -> io::Result<()> {
        if len > HEADER_LIMIT - self.offset {
            return Err(invalid("Превышен лимит заголовка GGUF"));
        }
        self.offset += len;
        Ok(())
    }

    pub fn bytes<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        self.reserve(N as u64)?;
        let mut bytes = [0; N];
        self.stream.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    pub fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.bytes()?))
    }

    pub fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.bytes()?))
    }

    pub fn unsigned(&mut self, ty: u32) -> io::Result<u64> {
        match ty {
            0 => Ok(u8::from_le_bytes(self.bytes()?).into()),
            2 => Ok(u16::from_le_bytes(self.bytes()?).into()),
            4 => self.u32().map(u64::from),
            10 => self.u64(),
            _ => Err(invalid("Ожидалось беззнаковое целое GGUF")),
        }
    }

    pub fn string(&mut self, limit: u64) -> io::Result<String> {
        let len = self.u64()?;
        if len > limit {
            return Err(invalid("Превышен лимит строки GGUF"));
        }
        self.reserve(len)?;
        let mut bytes = vec![0; len as usize];
        self.stream.read_exact(&mut bytes)?;
        String::from_utf8(bytes).map_err(|_| invalid("Строка GGUF не в UTF-8"))
    }

    pub fn skip(&mut self, mut len: u64) -> io::Result<()> {
        self.reserve(len)?;
        let mut buffer = [0; 8192];
        while len != 0 {
            let count = len.min(buffer.len() as u64) as usize;
            self.stream.read_exact(&mut buffer[..count])?;
            len -= count as u64;
        }
        Ok(())
    }

    pub fn skip_value(&mut self, ty: u32, depth: u8) -> io::Result<()> {
        if let Some(size) = scalar_size(ty) {
            return self.skip(size);
        }
        match ty {
            8 => {
                let len = self.u64()?;
                if len > STRING_LIMIT {
                    return Err(invalid("Превышен лимит строки GGUF"));
                }
                self.skip(len)
            }
            9 if depth < 4 => {
                let element = self.u32()?;
                let count = self.u64()?;
                if count > ARRAY_LIMIT || element > 12 || (element == 9 && depth == 3) {
                    return Err(invalid("Недопустимый массив GGUF"));
                }
                if let Some(size) = scalar_size(element) {
                    return self.skip(count * size);
                }
                for _ in 0..count {
                    self.skip_value(element, depth + 1)?;
                }
                Ok(())
            }
            _ => Err(invalid("Недопустимый тип или вложенность GGUF")),
        }
    }
}

fn scalar_size(ty: u32) -> Option<u64> {
    match ty {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        _ => None,
    }
}

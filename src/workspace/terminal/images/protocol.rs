//! Strip only iTerm2 file messages from the byte stream. PTY read boundaries
//! need not coincide with an escape, header, base64 quartet or terminator.
use super::Image;
use crate::workspace::terminal::session::Event;

const PREFIX: &[u8] = b"\x1b]1337;";
const MAX_ENCODED: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(in crate::workspace::terminal) struct Protocol {
    prefix: usize,
    body: Vec<u8>,
    escaped: bool,
    discard: bool,
    multipart: Option<(Options, Vec<u8>)>,
}

#[derive(Clone, Copy, Default)]
pub(super) enum Dimension {
    #[default]
    Auto,
    Cells(f32),
    Pixels(f32),
    Percent(f32),
}

impl Dimension {
    fn parse(value: &str) -> Option<Self> {
        if value == "auto" {
            return Some(Self::Auto);
        }
        let (number, unit) = if let Some(n) = value.strip_suffix("px") {
            (n, Self::Pixels as fn(f32) -> Self)
        } else if let Some(n) = value.strip_suffix('%') {
            (n, Self::Percent as fn(f32) -> Self)
        } else {
            (value, Self::Cells as fn(f32) -> Self)
        };
        let n = number.parse::<u32>().ok()?;
        (n > 0).then(|| unit(n as f32))
    }

    pub(super) fn resolve(self, cell: f32, extent: f32, scale: f32) -> Option<f32> {
        match self {
            Self::Auto => None,
            Self::Cells(n) => Some(n * cell),
            Self::Pixels(n) => Some(n / scale),
            Self::Percent(n) => Some(extent * n / 100.),
        }
    }
}

#[derive(Default)]
pub(super) struct Options {
    pub width: Dimension,
    pub height: Dimension,
    pub stretch: bool,
}

impl Options {
    fn parse(header: &[u8]) -> Option<Self> {
        if header.len() > 8192 {
            return None;
        }
        let mut options = Self::default();
        let mut inline = false;
        for field in std::str::from_utf8(header).ok()?.split(';') {
            let Some((key, value)) = field.split_once('=') else {
                continue;
            };
            match key {
                "inline" => inline = value == "1",
                "width" => options.width = Dimension::parse(value)?,
                "height" => options.height = Dimension::parse(value)?,
                "preserveAspectRatio" => options.stretch = value == "0",
                _ => (),
            }
        }
        inline.then_some(options)
    }
}

impl Protocol {
    fn finish(&mut self) -> Option<Image> {
        let body = std::mem::take(&mut self.body);
        if std::mem::take(&mut self.discard) {
            self.multipart = None;
            return None;
        }
        if let Some(data) = body.strip_prefix(b"File=") {
            self.multipart = None;
            let split = data.iter().position(|&b| b == b':')?;
            return Image::decode(Options::parse(&data[..split])?, &data[split + 1..]);
        }
        if let Some(header) = body.strip_prefix(b"MultipartFile=") {
            self.multipart = Options::parse(header).map(|opts| (opts, Vec::new()));
        } else if let Some(part) = body.strip_prefix(b"FilePart=") {
            let (_, payload) = self.multipart.as_mut()?;
            if payload.len() + part.len() > MAX_ENCODED {
                self.multipart = None;
            } else {
                payload.extend_from_slice(part);
            }
        } else if body == b"FileEnd" {
            let (opts, data) = self.multipart.take()?;
            return Image::decode(opts, &data);
        }
        None
    }

    pub(in crate::workspace::terminal) fn feed(
        &mut self,
        bytes: &[u8],
        mut send: impl FnMut(Event) -> bool,
    ) -> bool {
        let mut text = Vec::with_capacity(bytes.len());
        for &byte in bytes {
            if self.prefix < PREFIX.len() {
                if byte != PREFIX[self.prefix] {
                    text.extend_from_slice(&PREFIX[..self.prefix]);
                    self.prefix = 0;
                }
                if byte == PREFIX[self.prefix] {
                    self.prefix += 1;
                } else {
                    text.push(byte);
                }
                continue;
            }
            if self.escaped && byte != b'\\' {
                // Another escape cancels a malformed OSC. Resume at that escape.
                self.body.clear();
                self.discard = false;
                self.escaped = false;
                self.multipart = None;
                self.prefix = if byte == b']' {
                    2
                } else {
                    text.extend([0x1b, byte]);
                    0
                };
            } else if self.escaped || byte == 7 {
                self.prefix = 0;
                self.escaped = false;
                if !text.is_empty() && !send(Event::Output(std::mem::take(&mut text))) {
                    return false;
                }
                if let Some(image) = self.finish()
                    && !send(Event::Image(image))
                {
                    return false;
                }
            } else if byte == 0x1b {
                self.escaped = true;
            } else if matches!(byte, 0x18 | 0x1a) {
                *self = Self::default();
            } else if self.body.len() >= MAX_ENCODED {
                self.discard = true;
            } else if !byte.is_ascii_whitespace() {
                self.body.push(byte);
            }
        }
        text.is_empty() || send(Event::Output(text))
    }
}

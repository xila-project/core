use crate::{get_body, parse_header, split_lines};

pub struct HttpResponseParser<'a>(&'a [u8]);

impl<'a> HttpResponseParser<'a> {
    pub fn from_buffer(buffer: &'a [u8]) -> Self {
        HttpResponseParser(buffer)
    }

    pub fn split_lines(&self) -> impl Iterator<Item = &'a [u8]> + Clone + 'a {
        split_lines(self.0)
    }

    pub fn get_status_code(&self) -> Option<u16> {
        let mut lines = self.split_lines();

        let status_line = lines.next()?;

        let mut parts = status_line.splitn(3, |&b| b == b' ');

        parts.next()?; // Skip HTTP version
        let status_code_str = parts.next()?;

        let status_code_str = core::str::from_utf8(status_code_str).ok()?;
        let status_code = status_code_str.parse::<u16>().ok()?;

        Some(status_code)
    }

    pub fn get_headers(&self) -> impl Iterator<Item = (&'a str, &'a str)> + 'a {
        let mut lines = self.split_lines();

        // Skip request line
        lines.next();

        lines
            .take_while(|line| !line.is_empty())
            .filter_map(parse_header)
    }

    pub fn get_body(&self) -> Option<&'a [u8]> {
        get_body(self.0)
    }
}

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_PACKET: usize = 256 * 1024;

pub type Failure = &'static str;

fn split_address(address: &str) -> Result<(String, u16), Failure> {
    const BAD: Failure = "bad_address";
    let address = address.trim();
    if address.is_empty() || address.len() > 253 || address.chars().any(|c| c.is_whitespace() || c == '/') {
        return Err(BAD);
    }
    if let Some(stripped) = address.strip_prefix('[') {
        let (host, rest) = stripped.split_once(']').ok_or(BAD)?;
        let port = match rest.strip_prefix(':') {
            Some(port) => port.parse::<u16>().ok().filter(|p| *p > 0).ok_or(BAD)?,
            None if rest.is_empty() => 25565,
            None => return Err(BAD),
        };
        if host.is_empty() {
            return Err(BAD);
        }
        return Ok((host.to_string(), port));
    }
    match address.rsplit_once(':') {
        Some((_host, port)) if !port.bytes().all(|b| b.is_ascii_digit()) => Ok((address.to_string(), 25565)),
        Some((host, port)) => {
            if host.is_empty() {
                return Err(BAD);
            }
            Ok((host.to_string(), port.parse::<u16>().ok().filter(|p| *p > 0).ok_or(BAD)?))
        }
        None => Ok((address.to_string(), 25565)),
    }
}

fn write_varint(out: &mut Vec<u8>, mut value: i32) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn read_varint(stream: &mut TcpStream) -> Result<i32, Failure> {
    let mut value = 0i32;
    for shift in (0..35).step_by(7) {
        let mut byte = [0u8; 1];
        stream.read_exact(&mut byte).map_err(|_| "unreachable")?;
        value |= ((byte[0] & 0x7f) as i32) << shift;
        if byte[0] & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err("not_minecraft")
}

fn io_failure(error: std::io::Error) -> Failure {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::ConnectionRefused => "refused",
        ErrorKind::TimedOut => "timeout",
        _ => "unreachable",
    }
}

pub fn check(address: &str) -> Result<(), Failure> {
    let (host, port) = split_address(address)?;
    let target = (host.as_str(), port).to_socket_addrs().map_err(io_failure)?.next().ok_or("unreachable")?;
    let mut stream = TcpStream::connect_timeout(&target, CONNECT_TIMEOUT).map_err(io_failure)?;
    stream.set_read_timeout(Some(IO_TIMEOUT)).map_err(|_| "unreachable")?;
    stream.set_write_timeout(Some(IO_TIMEOUT)).map_err(|_| "unreachable")?;

    let mut hello = Vec::new();
    write_varint(&mut hello, 0);
    write_varint(&mut hello, 47);
    write_varint(&mut hello, host.len() as i32);
    hello.extend_from_slice(host.as_bytes());
    hello.push((port >> 8) as u8);
    hello.push((port & 0xff) as u8);
    write_varint(&mut hello, 1);
    let mut framed = Vec::new();
    write_varint(&mut framed, hello.len() as i32);
    framed.extend_from_slice(&hello);
    framed.extend_from_slice(&[1, 0]);
    stream.write_all(&framed).map_err(io_failure)?;

    let length = read_varint(&mut stream)? as usize;
    if length == 0 || length > MAX_PACKET {
        return Err("not_minecraft");
    }
    let mut packet = vec![0u8; length];
    stream.read_exact(&mut packet).map_err(io_failure)?;
    let mut at = 0;
    let mut take_varint = || -> Result<i32, Failure> {
        let mut value = 0i32;
        for shift in (0..35).step_by(7) {
            let byte = *packet.get(at).ok_or("not_minecraft")?;
            at += 1;
            value |= ((byte & 0x7f) as i32) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("not_minecraft")
    };
    if take_varint()? != 0 {
        return Err("not_minecraft");
    }
    let text_len = take_varint()? as usize;
    let text = packet.get(at..at.saturating_add(text_len)).ok_or("not_minecraft")?;
    if text.is_empty() || text[0] != b'{' {
        return Err("not_minecraft");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

    fn frame(packet: &[u8]) -> Vec<u8> {
        let mut framed = Vec::new();
        write_varint(&mut framed, packet.len() as i32);
        framed.extend_from_slice(packet);
        framed
    }

    fn fake_server() -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut hello = [0u8; 512];
            let _ = stream.read(&mut hello);
            let json = br#"{"version":{"name":"1.21.4"},"players":{"online":2,"max":20}}"#;
            let mut packet = vec![0u8];
            write_varint(&mut packet, json.len() as i32);
            packet.extend_from_slice(json);
            stream.write_all(&frame(&packet)).unwrap();
        });
        (address, handle)
    }

    #[test]
    fn a_server_that_answers_is_working() {
        let (address, handle) = fake_server();
        assert_eq!(check(&address), Ok(()));
        handle.join().unwrap();
    }

    #[test]
    fn a_closed_port_is_refused() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        assert_eq!(check(&format!("127.0.0.1:{port}")), Err("refused"));
    }

    #[test]
    fn junk_addresses_are_rejected_without_dialling() {
        assert_eq!(check(""), Err("bad_address"));
        assert_eq!(check("   "), Err("bad_address"));
        assert_eq!(check("example:0"), Err("bad_address"));
        assert_eq!(check("example:99999"), Err("bad_address"));
        assert_eq!(check(":25565"), Err("bad_address"));
    }

    #[test]
    fn a_bare_host_gets_java_own_port() {
        assert_eq!(split_address("play.example.com"), Ok(("play.example.com".to_string(), 25565)));
        assert_eq!(split_address("play.example.com:25570"), Ok(("play.example.com".to_string(), 25570)));
    }
}

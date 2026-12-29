//! Connections from this user only.
//!
//! The server listens on `127.0.0.1`, so nothing on another computer reaches
//! it, but every user of this computer could. The kernel knows which user
//! owns the other end of a connection on this computer: Linux lists every
//! TCP socket with its owner in `/proc/net/tcp`. A connection whose other end
//! is not this user's, or whose owner cannot be found, is closed before a
//! byte of it is read.

use std::net::SocketAddr;

/// The owner of the socket that is at `local` and connected to `remote`, in
/// the text of `/proc/net/tcp`. Only IPv4 sockets are listed there, which is
/// all a server on `127.0.0.1` sees.
pub fn owner_in(table: &str, local: SocketAddr, remote: SocketAddr) -> Option<u32> {
    let (SocketAddr::V4(local), SocketAddr::V4(remote)) = (local, remote) else {
        return None;
    };
    let address = |a: std::net::SocketAddrV4| {
        // The kernel writes the address as one number in this computer's byte
        // order, and the port in hexadecimal.
        format!(
            "{:08X}:{:04X}",
            u32::from_ne_bytes(a.ip().octets()),
            a.port()
        )
    };
    let (local, remote) = (address(local), address(remote));
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        // sl local_address rem_address st tx:rx tr:when retrnsmt uid ...
        (fields.len() > 7 && fields[1] == local && fields[2] == remote)
            .then(|| fields[7].parse().ok())
            .flatten()
    })
}

/// Whether the other end of the connection from `peer` to this server at
/// `server` belongs to this user. From the client's side, its socket is at
/// `peer` and connected to `server`.
pub fn is_own(server: SocketAddr, peer: SocketAddr) -> bool {
    let Ok(table) = std::fs::read_to_string("/proc/net/tcp") else {
        return false;
    };
    owner_in(&table, peer, server) == Some(unsafe { libc::getuid() })
}

/// A listener that hands on only the connections of this user.
pub struct OwnUser(pub tokio::net::TcpListener);

impl axum::serve::Listener for OwnUser {
    type Io = tokio::net::TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.0.accept().await {
                Ok((stream, peer)) => {
                    let Ok(server) = stream.local_addr() else {
                        continue;
                    };
                    if is_own(server, peer) {
                        return (stream, peer);
                    }
                    tracing::warn!("Refused a connection from another user of this computer");
                }
                Err(e) => {
                    // Out of file descriptors, most likely: wait, as axum's
                    // own listener does.
                    tracing::warn!("Cannot accept a connection: {e}");
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn the_owner_of_a_connection_is_found_in_the_table() {
        // 127.0.0.1 is 0100007F on a little-endian computer.
        let ip = format!("{:08X}", u32::from_ne_bytes([127, 0, 0, 1]));
        let table = format!(
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
             0: {ip}:B7D9 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 1 1\n\
             1: {ip}:D431 {ip}:B7D9 01 00000000:00000000 00:00000000 00000000  1001        0 2 1\n\
             2: {ip}:B7D9 {ip}:D431 01 00000000:00000000 00:00000000 00000000  1000        0 3 1\n"
        );
        // 0xB7D9 = 47065, 0xD431 = 54321.
        let server = addr("127.0.0.1:47065");
        let peer = addr("127.0.0.1:54321");
        assert_eq!(owner_in(&table, peer, server), Some(1001));
        assert_eq!(owner_in(&table, addr("127.0.0.1:1"), server), None);
    }

    #[tokio::test]
    async fn a_connection_of_this_user_is_own_and_others_are_not_found() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = listener.local_addr().unwrap();
        let client = tokio::net::TcpStream::connect(server).await.unwrap();
        let (_accepted, peer) = listener.accept().await.unwrap();
        assert_eq!(peer, client.local_addr().unwrap());
        assert!(is_own(server, peer));
        // A connection the table does not have is not taken for this user's.
        assert!(!is_own(server, addr("127.0.0.1:1")));
    }
}

//! Receiving SSDP messages from a socket.
//!
//! The same loop serves the search sockets (unicast answers) and the shared
//! listener socket (multicast `NOTIFY` announcements).

use std::io;
use std::net::IpAddr;
use std::sync::Arc;

use tokio::net::UdpSocket;
use tokio::sync::mpsc::{Sender, error::TrySendError};
use tracing::debug;

use super::message::{Message, parse};
use super::socket::recv_datagram;

/// A parsed message together with the address it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    /// The message.
    pub message: Message,
    /// The sender's IP address.
    pub from: IpAddr,
}

/// Reads datagrams from `socket`, parses them and sends the interesting ones to `output`.
///
/// - Malformed packets and other control points' searches are dropped.
/// - If `output` is full, the packet is dropped instead of waiting, so a slow
///   consumer can never stall the network side.
/// - Errors that only say "an earlier packet of ours was unreachable" (which
///   Windows reports on the receiving side of a UDP socket) are ignored, and
///   so is an oversized datagram that Windows reports as an error.
///
/// Returns `Ok(())` once `output` is closed, and an error for a failure of the
/// socket itself. Stop the loop from outside by aborting the task or dropping it.
pub async fn receive_loop(socket: Arc<UdpSocket>, output: Sender<Received>) -> io::Result<()> {
    loop {
        let (data, from) = match recv_datagram(&socket).await {
            Ok(received) => received,
            Err(error) if is_transient(&error) => {
                debug!(%error, "ignoring a transient receive error");
                tokio::task::yield_now().await;
                continue;
            }
            Err(error) => return Err(error),
        };

        let message = match parse(&data) {
            Ok(Some(message)) => message,
            Ok(None) => continue,
            Err(error) => {
                debug!(%from, %error, "dropping an unusable packet");
                continue;
            }
        };

        match output.try_send(Received {
            message,
            from: from.ip(),
        }) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => debug!(%from, "output is full, dropping a message"),
            Err(TrySendError::Closed(_)) => return Ok(()),
        }
    }
}

fn is_transient(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::InvalidData
            | io::ErrorKind::Interrupted
            | io::ErrorKind::WouldBlock
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    const BYEBYE: &str = "NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nNT: upnp:rootdevice\r\nNTS: ssdp:byebye\r\nUSN: uuid:dev1::upnp:rootdevice\r\n\r\n";

    async fn listening() -> (Arc<UdpSocket>, UdpSocket) {
        let receiver = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        sender
            .connect(receiver.local_addr().unwrap())
            .await
            .unwrap();
        (receiver, sender)
    }

    #[tokio::test]
    async fn junk_is_dropped_and_the_next_message_still_arrives() {
        let (receiver, sender) = listening().await;
        let (output, mut messages) = mpsc::channel(4);
        let task = tokio::spawn(receive_loop(receiver, output));
        sender.send(b"this is not ssdp").await.unwrap();
        sender
            .send(b"M-SEARCH * HTTP/1.1\r\nST: ssdp:all\r\n\r\n")
            .await
            .unwrap();
        sender.send(BYEBYE.as_bytes()).await.unwrap();
        let received = messages.recv().await.unwrap();
        assert!(matches!(received.message, Message::ByeBye(_)));
        assert!(received.from.is_loopback());
        task.abort();
    }

    #[tokio::test]
    async fn a_full_output_drops_the_message_and_a_closed_one_ends_the_loop() {
        let (receiver, sender) = listening().await;
        let (output, mut messages) = mpsc::channel(1);
        let task = tokio::spawn(receive_loop(receiver, output));
        // the second message finds the output full and is dropped
        sender.send(BYEBYE.as_bytes()).await.unwrap();
        sender.send(BYEBYE.as_bytes()).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(messages.try_recv().is_ok());
        assert!(messages.try_recv().is_err(), "only one fitted");
        // nobody listens any more: the next message ends the loop
        drop(messages);
        sender.send(BYEBYE.as_bytes()).await.unwrap();
        assert!(task.await.unwrap().is_ok());
    }

    #[test]
    fn only_the_errors_that_say_an_earlier_packet_bounced_are_ignored() {
        for kind in [
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::ConnectionRefused,
            io::ErrorKind::InvalidData,
            io::ErrorKind::Interrupted,
            io::ErrorKind::WouldBlock,
        ] {
            assert!(is_transient(&io::Error::from(kind)), "{kind:?}");
        }
        assert!(!is_transient(&io::Error::from(
            io::ErrorKind::PermissionDenied
        )));
    }
}

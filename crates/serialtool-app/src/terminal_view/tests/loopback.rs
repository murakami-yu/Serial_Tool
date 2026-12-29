//! Exercise the real SSH transport, PTY and terminal canvas without a remote host.
use super::*;
use russh::{
    ChannelId, CryptoVec,
    server::{self, Session},
};
use serialtool_backends::runtime::shared_runtime;

struct EchoShell {
    sizes: crossbeam_channel::Sender<(u32, u32)>,
}

impl server::Handler for EchoShell {
    type Error = russh::Error;

    async fn auth_password(
        &mut self,
        user: &str,
        password: &str,
    ) -> Result<server::Auth, Self::Error> {
        Ok(if user == "tester" && password == "test" {
            server::Auth::Accept
        } else {
            server::Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        _: russh::Channel<server::Msg>,
        _: &mut Session,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        session.data(channel, CryptoVec::from_slice(b"READY> "))
    }

    async fn window_change_request(
        &mut self,
        _: ChannelId,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        let _ = self.sizes.send((cols, rows));
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match data {
            b"\r" => session.close(channel),
            b"\x7f" => session.data(channel, CryptoVec::from_slice(b"\x08 \x08")),
            b"\t" => session.data(channel, CryptoVec::from_slice(b"-complete")),
            _ => session.data(channel, CryptoVec::from_slice(data)),
        }
    }
}

fn key(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

pub(crate) fn echo_server() -> (u16, Receiver<(u32, u32)>, tokio::task::JoinHandle<()>) {
    let (sizes, observed) = crossbeam_channel::unbounded();
    let listener = shared_runtime()
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = shared_runtime().spawn(async move {
        let cfg = server::Config {
            keys: vec![
                russh::keys::PrivateKey::random(
                    &mut russh::keys::ssh_key::rand_core::OsRng,
                    russh::keys::Algorithm::Ed25519,
                )
                .unwrap(),
            ],
            ..Default::default()
        };
        let (stream, _) = listener.accept().await.unwrap();
        let _ = server::run_stream(Arc::new(cfg), stream, EchoShell { sizes }).await;
    });
    (port, observed, server)
}

#[test]
fn ssh_pty_echo_edit_disconnect_and_close() {
    let mut ws = Workspace::new();
    let (port, observed, server) = echo_server();
    ws.state.open_ssh_tab(
        SshConfig::with_password("127.0.0.1", port, "tester", "test"),
        &ws.ctx,
        1000,
    );
    ws.frame(vec![]);
    let challenge = ws.state.pending_host_key.take().unwrap_or_else(|| {
        ws.state
            .host_key_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
    });
    assert_eq!(challenge.port, port);
    challenge
        .responder
        .send(HostKeyDecision::AcceptOnce)
        .unwrap();
    ws.wait_for(|tab| tab.dump_scrollback_text().contains("READY>"));
    // Check both the initial PTY and the next resize, as the screen and remote
    // shell must agree on the wrap column even after a change in font size.
    for size in [14., 17.] {
        ws.state.tabs[2].font_size = size;
        ws.wait_for(|tab| tab.pending_resize.is_none());
        let tab = &ws.state.tabs[2];
        let expected = (u32::from(tab.cols), u32::from(tab.rows));
        let deadline = Instant::now() + Duration::from_secs(3);
        while observed
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap()
            != expected
        {}
    }
    ws.frame(vec![
        Event::Text("lsx".into()),
        key(Key::Backspace),
        key(Key::Tab),
    ]);
    ws.frame(vec![Event::Ime(ImeEvent::Preedit {
        text: "zh".into(),
        active_range_chars: None,
    })]);
    ws.frame(vec![Event::Ime(ImeEvent::Commit("中".into()))]);
    ws.wait_for(|tab| tab.dump_scrollback_text().contains("READY> ls-complete中"));
    let prefix = "READY> ls-complete中";
    let padding = "x".repeat(usize::from(ws.state.tabs[2].cols) - prefix.chars().count() - 1);
    ws.frame(vec![Event::Text(format!("{padding}Z"))]);
    let expected = format!("{prefix}{padding}\nZ\n");
    ws.wait_for(|tab| tab.dump_scrollback_text().ends_with(&expected));
    ws.frame(vec![key(Key::Enter)]);
    ws.wait_for(|tab| !tab.is_connected);
    ws.click_tab(2, true);
    assert_eq!(ws.state.tabs.len(), 2);
    assert_eq!(ws.state.active_tab_idx, 1);
    server.abort();
}

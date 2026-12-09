//! Just enough RTSP (RFC 2326) to publish to MediaMTX: `ANNOUNCE` a
//! description of the tracks, `SETUP` each over UDP, `RECORD`, and keep
//! the control connection open while the stream runs. The media itself
//! goes from the engine's plain transports straight to the ports MediaMTX
//! gives; closing the connection ends the stream there.

use std::{net::IpAddr, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Url;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};

/// How long MediaMTX has to answer a request.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// The largest answer read, headers and body.
const MAX_ANSWER: usize = 16 * 1024;

/// One track to publish: its media kind, payload type, `rtpmap` and
/// `fmtp` values, and the local RTP and RTCP ports it is sent from.
#[derive(Clone, Debug)]
pub struct Track {
    pub kind: &'static str,
    pub payload_type: u8,
    pub rtpmap: String,
    pub fmtp: Option<String>,
    pub ports: (u16, u16),
}

/// A publishing session. Dropping it closes the connection, which ends
/// the stream.
pub struct Session {
    stream: BufReader<TcpStream>,
    base: String,
    authorization: Option<String>,
    session: String,
    cseq: u32,
    /// The address MediaMTX was reached at, where the media goes.
    pub server_ip: IpAddr,
    /// MediaMTX's RTP and RTCP ports, by track.
    pub server_ports: Vec<(u16, u16)>,
}

/// Whether `ip` is this machine or a private network: loopback, private
/// (RFC 1918, shared address space as overlay networks use, unique local),
/// or link-local.
pub fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return private(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// The session description of `tracks`.
pub fn describe(tracks: &[Track], ip: IpAddr) -> String {
    let family = if ip.is_ipv4() { "IP4" } else { "IP6" };
    let mut sdp =
        format!("v=0\r\no=- 0 0 IN {family} {ip}\r\ns=Muster\r\nc=IN {family} {ip}\r\nt=0 0\r\n");
    for (index, track) in tracks.iter().enumerate() {
        let pt = track.payload_type;
        sdp.push_str(&format!(
            "m={} 0 RTP/AVP {pt}\r\na=control:trackID={index}\r\na=rtpmap:{pt} {}\r\n",
            track.kind, track.rtpmap
        ));
        if let Some(fmtp) = &track.fmtp {
            sdp.push_str(&format!("a=fmtp:{pt} {fmtp}\r\n"));
        }
    }
    sdp
}

/// Publishes `tracks` at `path` on the RTSP server at `url`
/// (`rtsp://[user:password@]host[:port]`), with Basic authentication when
/// the URL carries credentials.
pub async fn publish(url: &Url, path: &str, tracks: &[Track]) -> Result<Session> {
    let host = url.host_str().context("The RTSP URL has no host")?;
    let port = url.port().unwrap_or(554);
    let stream = timeout(ANSWER_WITHIN, TcpStream::connect((host, port)))
        .await
        .context("RTSP server did not accept the connection in time")?
        .context("Could not reach the RTSP server")?;
    let server_ip = stream.peer_addr()?.ip();
    // Basic authentication is readable by anyone on the way: never sent
    // beyond this machine or a private network.
    if !url.username().is_empty() && !private(server_ip) {
        bail!(
            "Not sending the RTSP password unencrypted to {server_ip}: \
             MediaMTX must be on this machine or a private network"
        );
    }
    let authorization = (!url.username().is_empty()).then(|| {
        let password = url.password().unwrap_or_default();
        let user = percent(url.username());
        format!(
            "Basic {}",
            STANDARD.encode(format!("{user}:{}", percent(password)))
        )
    });
    let host = match server_ip {
        IpAddr::V6(_) if host.parse::<IpAddr>().is_ok() => format!("[{host}]"),
        _ => host.to_owned(),
    };
    let mut session = Session {
        stream: BufReader::new(stream),
        base: format!("rtsp://{host}:{port}/{path}"),
        authorization,
        session: String::new(),
        cseq: 0,
        server_ip,
        server_ports: Vec::new(),
    };
    let base = session.base.clone();
    session
        .request(
            "ANNOUNCE",
            &base,
            &[("Content-Type", "application/sdp")],
            describe(tracks, server_ip).as_bytes(),
        )
        .await?;
    for (index, track) in tracks.iter().enumerate() {
        let transport = format!(
            "RTP/AVP/UDP;unicast;client_port={}-{};mode=record",
            track.ports.0, track.ports.1
        );
        let headers = session
            .request(
                "SETUP",
                &format!("{base}/trackID={index}"),
                &[("Transport", &transport)],
                b"",
            )
            .await?;
        if session.session.is_empty() {
            let id = header(&headers, "session").context("SETUP gave no session")?;
            session.session = id.split(';').next().unwrap_or(id).trim().to_owned();
        }
        let transport = header(&headers, "transport").context("SETUP gave no transport")?;
        session.server_ports.push(
            server_ports(transport)
                .with_context(|| format!("SETUP gave no server ports: {transport}"))?,
        );
    }
    session.request("RECORD", &base, &[], b"").await?;
    Ok(session)
}

impl Session {
    /// Asks the server something trivial, so it knows the publisher is
    /// still there; an error means the stream is over.
    pub async fn keep_alive(&mut self) -> Result<()> {
        let base = self.base.clone();
        self.request("OPTIONS", &base, &[], b"").await.map(drop)
    }

    /// Ends the stream on the server at once; it would otherwise wait for
    /// its session to time out.
    pub async fn teardown(mut self) {
        let base = self.base.clone();
        if let Err(error) = self.request("TEARDOWN", &base, &[], b"").await {
            tracing::debug!(error = format!("{error:#}"), "RTSP TEARDOWN failed");
        }
    }

    /// Sends one request and reads its answer; anything but `200` is an
    /// error. Returns the answer's headers, lowercased.
    async fn request(
        &mut self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<Vec<(String, String)>> {
        self.cseq += 1;
        let mut request = format!("{method} {url} RTSP/1.0\r\nCSeq: {}\r\n", self.cseq);
        request.push_str("User-Agent: Muster\r\n");
        if let Some(authorization) = &self.authorization {
            request.push_str(&format!("Authorization: {authorization}\r\n"));
        }
        if !self.session.is_empty() {
            request.push_str(&format!("Session: {}\r\n", self.session));
        }
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        if !body.is_empty() {
            request.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        request.push_str("\r\n");
        let mut bytes = request.into_bytes();
        bytes.extend_from_slice(body);
        timeout(ANSWER_WITHIN, async {
            self.stream.get_mut().write_all(&bytes).await?;
            read_answer(&mut self.stream).await
        })
        .await
        .map_err(|_| anyhow!("RTSP {method}: no answer in time"))?
        .with_context(|| format!("RTSP {method}"))
    }
}

/// Reads one answer: `200` gives its headers, anything else an error.
async fn read_answer(stream: &mut BufReader<TcpStream>) -> Result<Vec<(String, String)>> {
    let mut read = 0;
    let mut line = String::new();
    stream.read_line(&mut line).await?;
    read += line.len();
    let status = line.trim_end().to_owned();
    let mut parts = status.splitn(3, ' ');
    let (version, code) = (parts.next(), parts.next());
    if version != Some("RTSP/1.0") {
        bail!("not an RTSP answer: {status:?}");
    }
    let mut headers = Vec::new();
    loop {
        line.clear();
        if stream.read_line(&mut line).await? == 0 {
            bail!("connection closed");
        }
        read += line.len();
        if read > MAX_ANSWER {
            bail!("answer too large");
        }
        let text = line.trim_end();
        if text.is_empty() {
            break;
        }
        if let Some((name, value)) = text.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    let length: usize = header(&headers, "content-length")
        .and_then(|length| length.parse().ok())
        .unwrap_or(0);
    if read + length > MAX_ANSWER {
        bail!("answer too large");
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await?;
    if code != Some("200") {
        bail!("refused: {status}");
    }
    Ok(headers)
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// `server_port=a-b` from a `Transport` header.
fn server_ports(transport: &str) -> Option<(u16, u16)> {
    let ports = transport
        .split(';')
        .find_map(|part| part.trim().strip_prefix("server_port="))?;
    let (rtp, rtcp) = ports.split_once('-').unwrap_or((ports, ""));
    let rtp: u16 = rtp.parse().ok()?;
    let rtcp = rtcp.parse().unwrap_or(rtp.checked_add(1)?);
    Some((rtp, rtcp))
}

/// A URL's percent-encoded user or password, decoded.
fn percent(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|b| (*b as char).to_digit(16));
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, ..) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_private_network() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.1",
            "192.168.1.1",
            "169.254.0.1",
            "100.64.0.1",
            "100.127.0.1",
            "::1",
            "fd00::1",
            "fc00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(private(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "203.0.113.7",
            "8.8.8.8",
            "172.32.0.1",
            "100.128.0.1",
            "100.63.0.1",
            "2001:db8::1",
            "2606:4700::1",
            "::ffff:8.8.8.8",
            "fec0::1",
        ] {
            assert!(!private(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn describes_tracks() {
        let tracks = [
            Track {
                kind: "video",
                payload_type: 102,
                rtpmap: "H264/90000".into(),
                fmtp: Some("packetization-mode=1;profile-level-id=42e01f".into()),
                ports: (40000, 40001),
            },
            Track {
                kind: "audio",
                payload_type: 100,
                rtpmap: "opus/48000/2".into(),
                fmtp: None,
                ports: (40002, 40003),
            },
        ];
        assert_eq!(
            describe(&tracks, "127.0.0.1".parse().unwrap()),
            "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=Muster\r\nc=IN IP4 127.0.0.1\r\nt=0 0\r\n\
             m=video 0 RTP/AVP 102\r\na=control:trackID=0\r\na=rtpmap:102 H264/90000\r\n\
             a=fmtp:102 packetization-mode=1;profile-level-id=42e01f\r\n\
             m=audio 0 RTP/AVP 100\r\na=control:trackID=1\r\na=rtpmap:100 opus/48000/2\r\n"
        );
    }

    #[test]
    fn reads_server_ports() {
        assert_eq!(
            server_ports("RTP/AVP/UDP;unicast;client_port=4000-4001;server_port=18000-18001"),
            Some((18000, 18001))
        );
        assert_eq!(server_ports("RTP/AVP;server_port=9000"), Some((9000, 9001)));
        assert_eq!(server_ports("RTP/AVP/TCP;interleaved=0-1"), None);
        assert_eq!(server_ports("RTP/AVP;server_port=x-y"), None);
    }

    #[test]
    fn decodes_credentials() {
        assert_eq!(percent("p%40ss%3Aw%2"), "p@ss:w%2");
        assert_eq!(percent("plain"), "plain");
    }
}

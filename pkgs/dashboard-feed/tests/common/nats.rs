use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU32 = AtomicU32::new(0);

pub struct NatsServer {
    port: u16,
    dir: PathBuf,
    child: Child,
}

impl NatsServer {
    pub fn start() -> NatsServer {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "dashboard-feed-nats-{}-{}-{nanos}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create the nats ports dir");
        let child = match Command::new("nats-server")
            .args(["-a", "127.0.0.1", "-p", "-1", "--ports_file_dir"])
            .arg(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                panic!("nats-server not on PATH")
            }
            Err(e) => panic!("cannot run nats-server: {e}"),
        };
        let mut server = NatsServer {
            port: 0,
            dir,
            child,
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        server.port = server.read_port(deadline);
        server.wait_for_info(deadline);
        server
    }

    fn check_alive(&mut self) {
        if let Some(status) = self.child.try_wait().unwrap() {
            panic!("nats-server exited early: {status}");
        }
    }

    fn read_port(&mut self, deadline: Instant) -> u16 {
        let file = self
            .dir
            .join(format!("nats-server_{}.ports", self.child.id()));
        let prefix = "nats://127.0.0.1:";
        loop {
            if let Ok(text) = std::fs::read_to_string(&file) {
                if let Some(i) = text.find(prefix) {
                    let digits: String = text[i + prefix.len()..]
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect();
                    if let Ok(port) = digits.parse() {
                        return port;
                    }
                }
            }
            self.check_alive();
            if Instant::now() > deadline {
                panic!(
                    "nats-server did not report its port within 20 s ({})",
                    file.display()
                );
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn wait_for_info(&mut self, deadline: Instant) {
        let addr: SocketAddr = format!("127.0.0.1:{}", self.port).parse().unwrap();
        loop {
            if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut buf = [0u8; 4];
                if stream.read_exact(&mut buf).is_ok() && &buf == b"INFO" {
                    return;
                }
            }
            self.check_alive();
            if Instant::now() > deadline {
                panic!(
                    "nats-server on port {} did not answer with INFO within 20 s",
                    self.port
                );
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    pub fn url(&self) -> String {
        format!("nats://127.0.0.1:{}", self.port)
    }
}

impl Drop for NatsServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

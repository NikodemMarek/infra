use std::path::Path;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

use crate::cmd::{run, run_with_input, Result};
use crate::target::{Kind, Target};

pub struct Api {
    bin: &'static str,
    host: String,
}

// glab auth status calls the server, so an outage fails it too; only this phrase means no login.
fn glab_auth_error(host: &str, stderr: &str) -> String {
    let detail: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let detail = detail.join("\n");
    if detail.contains("has not been authenticated") {
        format!("no glab credential for {host}:\n{detail}")
    } else {
        format!("cannot check the glab login for {host} (is the server reachable?):\n{detail}")
    }
}

impl Api {
    pub fn connect(target: &Target) -> Result<Api> {
        let host = target.host.as_str();
        match target.kind {
            Kind::GitHub => {
                let out = run(&["gh", "auth", "token", "--hostname", host], false)?;
                if !out.ok || out.stdout.trim().is_empty() {
                    return Err(format!("no gh credential for {host}"));
                }
            }
            Kind::GitLab => {
                let out = run(&["glab", "auth", "status", "--hostname", host], false)?;
                if !out.ok {
                    return Err(glab_auth_error(host, &out.stderr));
                }
            }
        }
        Ok(Api {
            bin: target.kind.bin(),
            host: target.host.clone(),
        })
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let out = run(&[self.bin, "api", "--hostname", &self.host, path], true)?;
        self.decode(&out.stdout)
    }

    pub fn get_text(&self, path: &str) -> Result<String> {
        let mut args = vec![self.bin, "api", "--hostname", &self.host];
        if self.bin == "gh" {
            args.push("--allow-escape-sequences");
        }
        args.push(path);
        Ok(run(&args, true)?.stdout)
    }

    pub fn get_ndjson<T: DeserializeOwned>(&self, path: &str) -> Result<Vec<T>> {
        let out = run(
            &[
                self.bin,
                "api",
                "--hostname",
                &self.host,
                "--paginate",
                "--output",
                "ndjson",
                path,
            ],
            true,
        )?;
        out.stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| self.decode(line))
            .collect()
    }

    pub fn get_pages<T: DeserializeOwned>(&self, path: &str) -> Result<Vec<T>> {
        let out = run(
            &[
                self.bin,
                "api",
                "--hostname",
                &self.host,
                "--paginate",
                "--slurp",
                path,
            ],
            true,
        )?;
        let pages: Vec<Vec<T>> = self.decode(&out.stdout)?;
        Ok(pages.into_iter().flatten().collect())
    }

    pub fn send<T: DeserializeOwned>(&self, method: &str, path: &str, body: &Value) -> Result<T> {
        self.decode(&self.send_text(method, path, body)?)
    }

    pub fn send_text(&self, method: &str, path: &str, body: &Value) -> Result<String> {
        let out = run_with_input(
            &[
                self.bin,
                "api",
                "--hostname",
                &self.host,
                "-X",
                method,
                path,
                "--input",
                "-",
                "-H",
                "Content-Type: application/json",
            ],
            Some(body.to_string().as_str()),
            true,
        )?;
        Ok(out.stdout)
    }

    pub fn delete(&self, path: &str) -> Result<()> {
        run(
            &[
                self.bin,
                "api",
                "--hostname",
                &self.host,
                "-X",
                "DELETE",
                path,
            ],
            true,
        )?;
        Ok(())
    }

    pub fn post_file<T: DeserializeOwned>(&self, path: &str, file: &Path) -> Result<T> {
        let out = run(
            &[
                self.bin,
                "api",
                "--hostname",
                &self.host,
                "-X",
                "POST",
                path,
                "--form",
                &format!("file=@{}", file.display()),
            ],
            true,
        )?;
        self.decode(&out.stdout)
    }

    pub fn decode<T: DeserializeOwned>(&self, stdout: &str) -> Result<T> {
        serde_json::from_str(stdout)
            .map_err(|e| format!("`{}` returned an unexpected response: {e}", self.bin))
    }
}

#[derive(Deserialize)]
struct GraphqlResponse<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphqlError>,
}

#[derive(Deserialize)]
struct GraphqlError {
    message: String,
}

pub fn graphql<T: DeserializeOwned>(api: &Api, body: &Value) -> Result<T> {
    let response: GraphqlResponse<T> = api.send("POST", "graphql", body)?;
    if !response.errors.is_empty() {
        return Err(response
            .errors
            .into_iter()
            .map(|e| e.message)
            .collect::<Vec<_>>()
            .join("; "));
    }
    response
        .data
        .ok_or_else(|| "GraphQL response has no data".to_string())
}

pub fn quote(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

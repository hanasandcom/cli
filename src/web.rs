//! One isolated browser target per CLI session.
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::VecDeque,
    net::{Ipv4Addr, TcpStream},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};
thread_local! {static CURRENT:RefCell<Option<Page>>=const{RefCell::new(None)};}
pub fn close() {
    CURRENT.set(None)
}
struct Chrome {
    proc: Child,
    _profile: tempfile::TempDir,
}
impl Drop for Chrome {
    fn drop(&mut self) {
        let _ = self.proc.kill();
        let _ = self.proc.wait();
    }
}
struct Page {
    _chrome: Chrome,
    ws: WebSocket<TcpStream>,
    id: u64,
    session: String,
    log: VecDeque<String>,
    network: Traffic,
    mobile: bool,
}
fn check(start: Instant) -> Result<()> {
    ensure!(!crate::interrupt::cancelled(), "Cancelled");
    ensure!(
        start.elapsed() < Duration::from_secs(15),
        "Browser timed out"
    );
    Ok(())
}
#[derive(Default)]
struct Traffic {
    pending: std::collections::HashMap<String, String>,
    rows: VecDeque<(bool, String)>,
}
impl Traffic {
    fn observe(&mut self, e: &Value) {
        let p = &e["params"];
        let Some(id) = p["requestId"].as_str() else {
            return;
        };
        let method = e["method"].as_str().unwrap_or("");
        if method == "Network.requestWillBeSent" {
            let r = &p["request"];
            let Ok(url) = reqwest::Url::parse(r["url"].as_str().unwrap_or("")) else {
                return;
            };
            if !matches!(url.scheme(), "http" | "https") {
                return;
            }
            if self.pending.len() >= 256 {
                self.pending.clear()
            }
            let path = crate::nav::clip(url.path(), 110);
            self.pending.insert(
                id.into(),
                format!(
                    "{} {}{path}",
                    r["method"].as_str().unwrap_or("GET"),
                    url.host_str().unwrap_or("")
                ),
            );
            return;
        }
        if !matches!(method, "Network.responseReceived" | "Network.loadingFailed") {
            return;
        }
        let Some(request) = self.pending.remove(id) else {
            return;
        };
        let code = p["response"]["status"].as_f64().unwrap_or(0.) as u16;
        let label = if code == 0 {
            "failed".into()
        } else {
            code.to_string()
        };
        self.rows
            .push_back((code == 0 || code >= 400, format!("{label}  {request}")));
        if self.rows.len() > 100 {
            self.rows.pop_front();
        }
    }
    fn report(&self, errors: bool) -> String {
        self.rows
            .iter()
            .filter(|(bad, _)| *bad || !errors)
            .map(|(_, s)| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}
#[test]
fn scoped_traffic() {
    let mut t = Traffic::default();
    t.observe(&json!({"method":"Network.requestWillBeSent","params":{"requestId":"a","request":{"method":"GET","url":"https://example.org/a?secret=42","headers":{"Cookie":"x"}}}}));
    t.observe(&json!({"method":"Network.responseReceived","params":{"requestId":"a","response":{"status":404}}}));
    assert_eq!(t.report(true), "404  GET example.org/a")
}
fn console(msg: &Value) -> Option<String> {
    let p = &msg["params"];
    let line = match msg["method"].as_str()? {
        "Runtime.consoleAPICalled" => format!(
            "{}  {}",
            p["type"].as_str()?,
            p["args"]
                .as_array()?
                .iter()
                .take(12)
                .map(|v| {
                    if let Some(t) = v["value"].as_str().or(v["description"].as_str()) {
                        t.chars().take(512).collect::<String>()
                    } else {
                        v["value"].to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        ),
        "Runtime.exceptionThrown" => format!(
            "error  {}",
            p["exceptionDetails"]["exception"]["description"]
                .as_str()
                .or(p["exceptionDetails"]["text"].as_str())?
        ),
        "Log.entryAdded" => format!(
            "{}  {}",
            p["entry"]["level"].as_str()?,
            p["entry"]["text"].as_str()?
        ),
        _ => return None,
    };
    Some(crate::printable(
        &line.chars().take(1000).collect::<String>(),
    ))
}
impl Page {
    fn open(url: &str) -> Result<Self> {
        let url = crate::coding::address(url)?;
        let profile = tempfile::tempdir()?;
        let file = profile.path().join("DevToolsActivePort");
        let proc = Command::new(crate::coding::chrome()?)
            .args([
                "--headless",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-networking",
                "--disable-extensions",
                "--use-mock-keychain",
                "--password-store=basic",
                "--remote-debugging-port=0",
                "--remote-debugging-address=127.0.0.1",
            ])
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut chrome = Chrome {
            proc,
            _profile: profile,
        };
        let start = Instant::now();
        let (port, path) = loop {
            check(start)?;
            ensure!(chrome.proc.try_wait()?.is_none(), "Chrome exited");
            if let Ok(text) = std::fs::read_to_string(&file) {
                let mut lines = text.lines();
                if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                    if path.starts_with("/devtools/browser/") {
                        break (port.parse::<u16>()?, path.to_owned());
                    }
                }
            }
            thread::sleep(Duration::from_millis(60));
        };
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        stream.set_write_timeout(Some(Duration::from_secs(3)))?;
        let (ws, _) = tungstenite::client(format!("ws://127.0.0.1:{port}{path}"), stream)?;
        ws.get_ref()
            .set_read_timeout(Some(Duration::from_millis(250)))?;
        let mut s = Self {
            _chrome: chrome,
            ws,
            id: 0,
            session: String::new(),
            log: VecDeque::new(),
            network: Traffic::default(),
            mobile: false,
        };
        let target = s.call("Target.createTarget", json!({"url":"about:blank"}))?;
        let attached = s.call(
            "Target.attachToTarget",
            json!({"targetId":target["targetId"],"flatten":true}),
        )?;
        s.session = attached["sessionId"]
            .as_str()
            .context("No browser tab")?
            .into();
        for name in [
            "Page.enable",
            "Runtime.enable",
            "Log.enable",
            "Network.enable",
        ] {
            s.call(name, json!({}))?;
        }
        s.size(false)?;
        let result = s.call("Page.navigate", json!({"url":url.as_str()}))?;
        ensure!(result["errorText"].is_null(), "{}", result["errorText"]);
        let start = Instant::now();
        loop {
            check(start)?;
            thread::sleep(Duration::from_millis(80));
            if let Ok(v) =
                s.eval("document.readyState==='complete' && location.href!=='about:blank'")
            {
                if v == true {
                    break;
                }
            }
        }
        Ok(s)
    }
    fn call(&mut self, name: &str, params: Value) -> Result<Value> {
        self.id += 1;
        let mut q = json!({"method":name,"id":self.id,"params":params});
        if !self.session.is_empty() {
            q["sessionId"] = json!(self.session)
        }
        self.ws.send(Message::text(q.to_string()))?;
        let start = Instant::now();
        loop {
            check(start)?;
            let m = match self.ws.read() {
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue
                }
                other => other?,
            };
            if m.is_close() {
                bail!("Chrome closed")
            }
            if !m.is_text() {
                continue;
            }
            let mut v: Value = serde_json::from_str(m.to_text()?)?;
            if v["id"] == self.id {
                ensure!(v["error"].is_null(), "{}", v["error"]["message"]);
                return Ok(v["result"].take());
            }
            if v["sessionId"] == self.session {
                self.network.observe(&v)
            }
            if let Some(line) = console(&v) {
                if self.log.len() >= 100 {
                    self.log.pop_front();
                }
                self.log.push_back(line);
            }
        }
    }
    fn eval(&mut self, script: &str) -> Result<Value> {
        let mut r = self.call(
            "Runtime.evaluate",
            json!({"expression":script,"returnByValue":true}),
        )?;
        ensure!(
            r["exceptionDetails"].is_null(),
            "{}",
            r["exceptionDetails"]["exception"]["description"]
        );
        Ok(r["result"]["value"].take())
    }
    fn size(&mut self, mobile: bool) -> Result<()> {
        let (width, height) = if mobile { (390, 844) } else { (1440, 960) };
        self.call(
            "Emulation.setDeviceMetricsOverride",
            json!({"width":width,"height":height,"mobile":mobile,"deviceScaleFactor":1}),
        )?;
        self.mobile = mobile;
        thread::sleep(Duration::from_millis(180));
        Ok(())
    }
    fn pixels(&mut self) -> Result<Vec<u8>> {
        let r = self.call(
            "Page.captureScreenshot",
            json!({"format":"png","captureBeyondViewport":false}),
        )?;
        let bytes = STANDARD.decode(r["data"].as_str().context("No screenshot")?)?;
        ensure!(
            bytes.len() < 32 * 1024 * 1024 && bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "Invalid screenshot"
        );
        Ok(bytes)
    }
    fn shot(&mut self) -> Result<String> {
        let bytes = self.pixels()?;
        let path = std::env::current_dir()?.join(format!(
            "{}-{}.png",
            if self.mobile { "mobile" } else { "desktop" },
            uuid::Uuid::new_v4().simple()
        ));
        crate::actions::check_target(
            &path,
            &crate::auth::session_path()?,
            &crate::history::root()?,
        )?;
        crate::checkpoints::change(&path, None, Some(&bytes))?;
        Ok(path.display().to_string())
    }
    fn responsive(&mut self) -> Result<String> {
        let mut rows = Vec::new();
        for mobile in [false, true] {
            self.size(mobile)?;
            let dims = self.eval("[innerWidth,document.documentElement.scrollWidth]")?;
            let width = dims[0].as_i64().context("Missing width")?;
            let overflow = (dims[1].as_i64().context("Missing width")? - width).max(0);
            let mut status = if overflow > 0 {
                format!("overflow {overflow}px")
            } else {
                "fits".into()
            };
            if mobile && width > 390 {
                status.push_str(" · wide viewport")
            }
            rows.push(format!(
                "{}  {width}px  {status}  {}",
                if mobile { "Mobile" } else { "Desktop" },
                self.shot()?
            ));
        }
        Ok(rows.join("\n"))
    }
    fn run(&mut self, op: &str, arg: &str) -> Result<String> {
        match op{
 "text"=>return Ok(self.eval("(document.body?.innerText||'').slice(0,8192)")?.as_str().unwrap_or("").to_owned()),
 "wait"|"expect"=>{
 ensure!(!arg.is_empty(),"Missing expectation");
 let test=if op=="wait"{format!("!!document.querySelector({})?.getClientRects().length",json!(arg))}else{format!("document.body?.innerText.includes({})",json!(arg))};
 let start=Instant::now();
 loop{
 ensure!(!crate::interrupt::cancelled(),"Cancelled");
 if self.eval(&test)?==true{return Ok("Matched".into())}
 ensure!(start.elapsed()<Duration::from_secs(10),"Expected result missing");
 thread::sleep(Duration::from_millis(120));
 }
 }
 "scroll"|"select"=>{
 let (css,value)=if op=="select"{arg.split_once(" | ").context("select CSS | VALUE")?}else{(arg,"")};
 let action=if op=="select"{format!("if(e.tagName!=='SELECT'||e.disabled)throw Error('Select unavailable');e.value={};if(e.selectedIndex<0)throw Error('Option missing');for(const n of ['input','change'])e.dispatchEvent(new Event(n,{{bubbles:true}}));",json!(value))}else{String::new()};
 self.eval(&format!("(()=>{{const e=document.querySelector({});if(!e)throw Error('Element missing');e.scrollIntoView({{block:'center'}});{action}return true}})()",json!(css)))?;
 return Ok("Done".into())
 }
 "network"=>{self.eval("0")?;let report=self.network.report(arg=="errors");return Ok(if report.is_empty(){"No matching requests".into()}else{report})},
 "diagnose"=>{
 let layout=self.eval("({width:innerWidth,height:innerHeight,overflow:Math.max(0,document.documentElement.scrollWidth-innerWidth),broken:[...document.images].filter(i=>i.complete&&!i.naturalWidth).length})")?;
 let mut lines=vec![format!("{}×{} · overflow {}px · {} broken images",layout["width"],layout["height"],layout["overflow"],layout["broken"])];
 lines.extend(self.network.report(true).lines().take(12).map(String::from));
 lines.extend(self.log.iter().filter(|s|s.starts_with("error")).take(8).cloned());
 return Ok(lines.join("\n"))
 }
 "console"=>{self.eval("0")?;return Ok(if self.log.is_empty(){"No console messages.".into()}else{self.log.iter().cloned().collect::<Vec<_>>().join("\n")})},
 "shot"=>return self.shot(),
 "check"=>{let prev=self.mobile;let r=self.responsive();self.size(prev)?;return r},
 "mobile"|"desktop"=>self.size(op=="mobile")?,
 "click"|"fill"=>{
 let (selector,text)=if op=="fill"{arg.split_once(" | ").context("web fill CSS | TEXT")?}else{(arg,"")};
 let action=if op=="fill"{"if(!e.matches('input:not([type=file]):not([type=password]),textarea'))throw Error('Choose a text field');e.focus();e.select()"}else{"e.click()"};
 self.eval(&format!("(()=>{{const e=document.querySelector({});if(!e||!e.getClientRects().length||e.disabled)throw Error('No visible target');e.scrollIntoView({{block:'center'}});{action}}})()",json!(selector)))?;
 if op=="fill"{self.call("Input.insertText",json!({"text":text}))?;}
 thread::sleep(Duration::from_millis(150));
 }
 "open"=>{}
 _=>bail!("web open URL · text · click · fill · expect · console · shot · check · mobile · desktop · close")
 }
        let title = self.eval("document.title||location.host")?;
        Ok(title
            .as_str()
            .unwrap_or("Ready")
            .chars()
            .take(160)
            .collect())
    }
}
fn blank(img: &image::RgbImage) -> bool {
    let Some(first) = img.pixels().next() else {
        return true;
    };
    img.pixels().all(|p| p == first)
}
fn visual_delta(url: &str, mobile: bool, img: &image::RgbImage) -> String {
    type Sample = (String, image::RgbImage);
    thread_local! {static LAST:std::cell::RefCell<[Option<Sample>;2]>=std::cell::RefCell::default();}
    let sample = image::imageops::thumbnail(img, 144, 96);
    LAST.with_borrow_mut(|last| {
        let slot = &mut last[mobile as usize];
        let mut result = String::new();
        if let Some((prior, before)) = slot {
            if prior == url {
                let changed = before
                    .pixels()
                    .zip(sample.pixels())
                    .filter(|(a, b)| a.0.iter().zip(b.0).any(|(x, y)| x.abs_diff(y) > 20))
                    .count();
                result = format!(
                    " · {:.1}% visual change",
                    100.0 * changed as f64 / (144. * 96.)
                );
            }
        }
        *slot = Some((url.to_owned(), sample));
        result
    })
}
#[test]
fn visual_baselines() {
    let mut a = image::RgbImage::new(144, 96);
    assert_eq!(visual_delta("a", false, &a), "");
    assert_eq!(visual_delta("a", true, &a), "");
    a.fill(255);
    assert!(visual_delta("a", false, &a).contains("100.0%"));
    assert_eq!(visual_delta("b", false, &a), "");
}
pub fn audit(url: &str, expect: Option<&str>) -> Result<String> {
    ensure!(!crate::remote::active(), "Switch to local first");
    let mut page = Page::open(url)?;
    let mut rows = vec![];
    let mut failed = false;
    for mobile in [false, true] {
        page.size(mobile)?;
        let label = if mobile { "Mobile" } else { "Desktop" };
        let report=page.eval(r#"(()=>{
 const errors=[],root=document.documentElement;
 const overflow=root.scrollWidth-innerWidth;
 if(overflow>1)errors.push('overflow '+overflow+'px');
 if(innerWidth>390&&matchMedia('(pointer:coarse)').matches)errors.push('wide viewport');
 for(const node of document.querySelectorAll('img,button,[role=button],a')){
 if(errors.length>=8)break;
 const r=node.getBoundingClientRect();
 if(!r.width||!r.height)continue;
 const name=node.tagName+(node.id?'#'+node.id.slice(0,60):'');
 if(r.bottom>0&&r.top<innerHeight&&node.matches("button,[role=button],a[href]")&&!node.disabled&&getComputedStyle(node).visibility==="visible"){
 const x=r.left+r.width/2,y=r.top+r.height/2;
 if(x>0&&x<innerWidth&&y>0&&y<innerHeight){
 const cover=document.elementFromPoint(x,y);
 if(cover&&!node.contains(cover)&&!cover.contains(node)&&getComputedStyle(node).pointerEvents!=="none")
 errors.push(name+" covered by "+cover.tagName+" at "+Math.round(x)+","+Math.round(y));
 }
 }
 if(node.tagName==='IMG' &&node.complete&&node.currentSrc&&!node.naturalWidth)errors.push('broken '+name);
 if(node.clientWidth&&node.scrollWidth>node.clientWidth+2&&getComputedStyle(node).overflowX==='hidden'&&getComputedStyle(node).textOverflow!=='ellipsis')errors.push('clipped '+name);
 }
 return errors
 })()"#)?;
        let mut problems = report
            .as_array()
            .context("Missing layout report")?
            .iter()
            .filter_map(|s| s.as_str().map(crate::printable))
            .collect::<Vec<_>>();
        if mobile && page.eval("innerWidth")?.as_u64().is_some_and(|n| n > 391) {
            problems.push("wide viewport".into())
        }
        if let Some(text) = expect {
            if page.eval(&format!(
                "document.body.innerText.includes({})",
                json!(text)
            ))? != true
            {
                problems.push("missing text".into())
            }
        }
        let path = page.shot()?;
        let image = image::open(&path)?.to_rgb8();
        let delta = visual_delta(url, mobile, &image);
        if blank(&image) {
            problems.push("blank".into())
        }
        failed |= !problems.is_empty();
        let summary = if problems.is_empty() {
            "ok".to_owned()
        } else {
            problems.join(", ")
        };
        rows.push(format!("{label} · {summary}{delta} · {path}"));
    }
    Ok(format!(
        "{}\n{}",
        if failed {
            "Visual failed"
        } else {
            "Visual passed"
        },
        rows.join("\n")
    ))
}
#[test]
fn image_content() {
    let mut img = image::RgbImage::new(10, 10);
    assert!(blank(&img));
    img.put_pixel(1, 1, image::Rgb([200, 120, 0]));
    assert!(!blank(&img));
}
pub fn frame() -> Result<Vec<u8>> {
    CURRENT.with_borrow_mut(|p| p.as_mut().context("Page closed")?.pixels())
}
fn steps(raw: &str) -> Result<Vec<String>> {
    ensure!(raw.len() <= 32768, "Workflow too large");
    let values: Vec<String> =
        serde_json::from_str(raw).context("web flow [\"open URL\", \"expect TEXT\"]")?;
    ensure!(
        (1..=24).contains(&values.len())
            && values.iter().all(|s| matches!(
                s.split_whitespace().next(),
                Some(
                    "open"
                        | "text"
                        | "wait"
                        | "expect"
                        | "click"
                        | "fill"
                        | "select"
                        | "scroll"
                        | "shot"
                        | "mobile"
                        | "desktop"
                        | "check"
                        | "network"
                        | "diagnose"
                        | "console"
                )
            )),
        "Invalid workflow step"
    );
    ensure!(
        values
            .last()
            .is_some_and(|s| s.trim().starts_with("expect ") || s.trim().starts_with("wait ")),
        "End with expect TEXT or wait CSS"
    );
    Ok(values)
}
#[test]
fn workflows() {
    assert!(steps(r#"["click button","expect Done"]"#).is_ok());
    assert!(steps(r#"["flow []","expect Done"]"#).is_err());
    assert!(steps(r#"["click button"]"#).is_err());
}
pub fn execute(input: &str) -> Result<String> {
    ensure!(!crate::remote::active(), "Switch to local first");
    let (cmd, args) = input.trim().split_once(' ').unwrap_or((input.trim(), ""));
    if cmd == "flow" {
        let flow = steps(args)?;
        for (i, step) in flow.iter().enumerate() {
            ensure!(!crate::interrupt::cancelled(), "Cancelled");
            if let Err(e) = execute(step) {
                let report = execute("diagnose").unwrap_or_default();
                bail!("Step {} · {e}\n{report}", i + 1)
            }
        }
        return Ok(format!("Verified · {} steps", flow.len()));
    }
    if cmd == "close" {
        close();
        return Ok("Closed".into());
    }
    CURRENT.with_borrow_mut(|slot| {
        if cmd == "open" {
            *slot = Some(Page::open(args)?);
        }
        let page = slot.as_mut().context("web open URL")?;
        Ok(crate::printable(&page.run(cmd, args)?))
    })
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.strip_prefix('/').unwrap_or(prompt);
    let Some(input) = raw.strip_prefix("web ") else {
        return Ok(false);
    };
    if !prompt.starts_with('/')
        && !matches!(
            input.split_whitespace().next(),
            Some(
                "open"
                    | "text"
                    | "click"
                    | "fill"
                    | "flow"
                    | "select"
                    | "scroll"
                    | "wait"
                    | "expect"
                    | "network"
                    | "diagnose"
                    | "console"
                    | "shot"
                    | "check"
                    | "mobile"
                    | "desktop"
                    | "close"
            )
        )
    {
        return Ok(false);
    }
    println!("{}", execute(input)?);
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn errors() {
        assert_eq!(console(&json!({"method":"Runtime.exceptionThrown","params":{"exceptionDetails":{"text":"failure"}}})).unwrap(),"error  failure");
        assert!(console(&json!({"method":"Page.loadEventFired"})).is_none());
    }
}

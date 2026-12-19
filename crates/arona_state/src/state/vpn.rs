//! Built-in Mullvad VPN (userspace WireGuard, Arona-only) controller glue.

use super::*;
use arona_core::mullvad::{self, Relay};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum VpnStatus {
    #[default]
    Off,
    Connecting,
    Connected,
    Error(String),
}

type Started = Result<(arona_vpn::Vpn, Vec<Relay>, Relay), (String, Vec<Relay>)>;

impl BrowserController {
    pub fn vpn_logout(&mut self, cx: &mut Context<Self>) {
        self.vpn_disconnect(cx);
        mullvad::clear_login();
        self.vpn_has_login = false;
        cx.notify();
    }

    /// Cities available from the cached relay list, e.g. "Sweden, Gothenburg".
    pub fn vpn_cities(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .vpn_relays
            .iter()
            .map(|r| format!("{}, {}", r.country, r.city))
            .collect();
        v.dedup();
        v
    }

    /// Steps the chosen location through the city list.
    pub fn vpn_cycle_city(&mut self, step: i32, cx: &mut Context<Self>) {
        let cities = self.vpn_cities();
        if cities.is_empty() {
            return;
        }
        let cur = cities.iter().position(|c| *c == self.data.vpn_city).unwrap_or(0) as i32;
        let n = cities.len() as i32;
        self.data.vpn_city = cities[(cur + step).rem_euclid(n) as usize].clone();
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn vpn_set_city(&mut self, city: String, cx: &mut Context<Self>) {
        self.data.vpn_city = city;
        self.mark_dirty(cx);
        cx.notify();
    }

    pub fn vpn_disconnect(&mut self, cx: &mut Context<Self>) {
        self.vpn = None; // Drop stops the tunnel thread.
        self.vpn_status = VpnStatus::Off;
        cx.notify();
    }

    /// Connects (registering the device first when `account` is given or no login is stored).
    pub fn vpn_connect(&mut self, account: Option<String>, cx: &mut Context<Self>) {
        if self.vpn_status == VpnStatus::Connecting {
            return;
        }
        self.vpn = None;
        self.vpn_status = VpnStatus::Connecting;
        cx.notify();
        let city = self.data.vpn_city.clone();
        let (tx, rx) = flume::bounded::<Started>(1);
        std::thread::spawn(move || {
            let relays = mullvad::fetch_relays().unwrap_or_default();
            let res = (|| -> Result<(arona_vpn::Vpn, Relay), String> {
                let login = match (account.filter(|a| !a.trim().is_empty()), mullvad::load_login()) {
                    (Some(acc), _) => {
                        let acc: String = acc.chars().filter(|c| !c.is_whitespace()).collect();
                        let key = mullvad::new_private_key();
                        let address = mullvad::register_device(&acc, &arona_vpn::public_key(key))?;
                        let l = mullvad::Login { account: acc, private_key: key, address };
                        mullvad::save_login(&l)?;
                        l
                    }
                    (None, Some(l)) => l,
                    (None, None) => return Err("Enter your Mullvad account number".into()),
                };
                let relay = relays
                    .iter()
                    .find(|r| format!("{}, {}", r.country, r.city) == city)
                    .or(relays.first())
                    .ok_or("Could not load Mullvad servers")?
                    .clone();
                let vpn = arona_vpn::Vpn::start(relay.ip, relay.public_key, login.private_key, login.address)?;
                Ok((vpn, relay))
            })();
            let _ = tx.send(res.map(|(v, r)| (v, relays.clone(), r)).map_err(|e| (e, relays)));
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv_async().await else { return };
            let _ = this.update(cx, |c, cx| match res {
                Ok((vpn, relays, relay)) => {
                    c.vpn_relays = relays;
                    c.vpn_has_login = true;
                    c.data.vpn_city = format!("{}, {}", relay.country, relay.city);
                    c.vpn = Some(vpn);
                    c.mark_dirty(cx);
                    c.vpn_watch(cx);
                }
                Err((e, relays)) => {
                    if !relays.is_empty() {
                        c.vpn_relays = relays;
                    }
                    c.vpn_status = VpnStatus::Error(e);
                }
            });
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Polls the tunnel until it connects or fails.
    fn vpn_watch(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                let Ok(done) = this.update(cx, |c, cx| {
                    let Some(vpn) = &c.vpn else { return true };
                    let s = match vpn.status() {
                        arona_vpn::Status::Connecting => VpnStatus::Connecting,
                        arona_vpn::Status::Connected => VpnStatus::Connected,
                        arona_vpn::Status::Failed(e) => VpnStatus::Error(e),
                    };
                    let done = s != VpnStatus::Connecting;
                    if c.vpn_status != s {
                        c.vpn_status = s;
                        cx.notify();
                    }
                    done
                }) else {
                    return;
                };
                if done {
                    return;
                }
            }
        })
        .detach();
    }

    /// Loads the relay list in the background so the location picker has entries.
    pub fn vpn_load_relays(&mut self, cx: &mut Context<Self>) {
        if !self.vpn_relays.is_empty() || self.vpn_loading {
            return;
        }
        self.vpn_loading = true;
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(mullvad::fetch_relays().unwrap_or_default());
        });
        cx.spawn(async move |this, cx| {
            let Ok(r) = rx.recv_async().await else { return };
            let _ = this.update(cx, |c, cx| {
                c.vpn_relays = r;
                c.vpn_loading = false;
                cx.notify();
            });
        })
        .detach();
    }
}

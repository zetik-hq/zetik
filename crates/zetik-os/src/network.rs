//! Validated `systemd-networkd` and HTTP `CONNECT` proxy configuration.
//!
//! [`NetworkForm`] holds raw operator input. [`NetworkForm::validate`] checks
//! every field before anything touches the disk, and [`apply_network_form`]
//! writes the resulting drop-ins atomically through [`ApplianceHost`]. When a
//! field is invalid, no drop-in is created, changed, or removed.

// Rust guideline compliant 2026-12-12

use std::fmt::{self, Write as _};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::error::OsError;
use crate::host::ApplianceHost;

/// Most DNS servers accepted in one form.
pub const MAX_DNS_SERVERS: usize = 4;

/// Longest accepted value of one form field, in bytes.
pub const MAX_NETWORK_FIELD_BYTES: usize = 256;

/// Longest Linux interface name, in bytes (`IFNAMSIZ` minus the NUL).
pub const MAX_INTERFACE_NAME_BYTES: usize = 15;

/// Drop-in holding the HTTP `CONNECT` proxy environment.
pub const PROXY_DROPIN_NAME: &str = "90-zetik-proxy.conf";

/// Service unit whose `.d/` directory receives [`PROXY_DROPIN_NAME`].
///
/// `zetik-edge` makes every outbound connection (fleet uplink, DR upload),
/// so its environment is where the proxy takes effect.
pub const PROXY_UNIT: &str = "zetik-edge.service";

/// Hosts that always bypass the proxy, so the console reaches `zetik-edge`.
pub const PROXY_BYPASS: &str = "localhost,127.0.0.1,::1";

const MANAGED_HEADER: &str = "# Managed by zetik-tui.\n";
const MAX_DNS_NAME_BYTES: usize = 253;
const MAX_DNS_LABEL_BYTES: usize = 63;

/// How the interface obtains its address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressingMode {
    /// Address, gateway, and optionally DNS come from a DHCP lease.
    Dhcp,
    /// Address and gateway are entered by the operator.
    Static,
}

/// Raw operator input from the network screen.
///
/// `Debug` prints only the interface and mode: the proxy field may hold text
/// the operator did not mean to persist, such as credentials.
#[derive(Clone, PartialEq, Eq)]
pub struct NetworkForm {
    /// Interface name, such as `eth0`.
    pub interface: String,
    /// DHCP or static addressing.
    pub mode: AddressingMode,
    /// Static address in CIDR notation; ignored in DHCP mode.
    pub address: String,
    /// Static default gateway; ignored in DHCP mode.
    pub gateway: String,
    /// DNS servers separated by commas or spaces.
    pub dns: String,
    /// HTTP `CONNECT` proxy URL such as `http://proxy:3128`, empty for none.
    pub proxy: String,
}

impl fmt::Debug for NetworkForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NetworkForm")
            .field("interface", &self.interface)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl NetworkForm {
    /// Returns an empty DHCP form for `interface`.
    #[must_use]
    pub fn dhcp(interface: &str) -> Self {
        Self {
            interface: interface.to_owned(),
            mode: AddressingMode::Dhcp,
            address: String::new(),
            gateway: String::new(),
            dns: String::new(),
            proxy: String::new(),
        }
    }

    /// Checks every field and returns the settings to write.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidValue`] whose `what` names the faulty field
    /// (`interface`, `address`, `gateway`, `dns`, or `proxy`) and whose
    /// `reason` tells the operator how to fix it. Proxy credentials are never
    /// echoed back.
    pub fn validate(&self) -> Result<NetworkSettings, OsError> {
        for (what, value) in [
            ("interface", &self.interface),
            ("address", &self.address),
            ("gateway", &self.gateway),
            ("dns", &self.dns),
            ("proxy", &self.proxy),
        ] {
            if value.len() > MAX_NETWORK_FIELD_BYTES {
                return Err(invalid(
                    what,
                    format!("must be at most {MAX_NETWORK_FIELD_BYTES} bytes"),
                ));
            }
        }
        let interface = parse_interface(self.interface.trim())?;
        let addressing = match self.mode {
            AddressingMode::Dhcp => Addressing::Dhcp,
            AddressingMode::Static => {
                let address = parse_static_address(self.address.trim())?;
                let gateway = parse_gateway(self.gateway.trim(), address)?;
                Addressing::Static { address, gateway }
            }
        };
        let dns = parse_dns(&self.dns)?;
        let proxy = parse_proxy(self.proxy.trim())?;
        Ok(NetworkSettings {
            interface,
            addressing,
            dns,
            proxy,
        })
    }
}

/// An interface address with its prefix length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpCidr {
    addr: IpAddr,
    prefix: u8,
}

impl IpCidr {
    /// The host address.
    #[must_use]
    pub fn addr(&self) -> IpAddr {
        self.addr
    }

    /// The prefix length in bits.
    #[must_use]
    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    /// Whether `ip` lies in this subnet.
    #[must_use]
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, ip) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                let mask = v4_mask(self.prefix);
                u32::from(net) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                let mask = v6_mask(self.prefix);
                u128::from(net) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }

    fn network(&self) -> IpCidr {
        let addr = match self.addr {
            IpAddr::V4(ip) => IpAddr::V4(Ipv4Addr::from(u32::from(ip) & v4_mask(self.prefix))),
            IpAddr::V6(ip) => IpAddr::V6(Ipv6Addr::from(u128::from(ip) & v6_mask(self.prefix))),
        };
        IpCidr {
            addr,
            prefix: self.prefix,
        }
    }
}

impl fmt::Display for IpCidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.prefix)
    }
}

/// Validated addressing of the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Addressing {
    /// The address comes from DHCP.
    Dhcp,
    /// Operator-assigned address and default gateway.
    Static {
        /// Interface address.
        address: IpCidr,
        /// Default gateway.
        gateway: IpAddr,
    },
}

/// A validated HTTP `CONNECT` proxy without credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpProxy {
    host: String,
    port: u16,
}

impl HttpProxy {
    /// Proxy host: a DNS name or an IP address.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Proxy TCP port.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }
}

impl fmt::Display for HttpProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host.contains(':') {
            write!(f, "http://[{}]:{}", self.host, self.port)
        } else {
            write!(f, "http://{}:{}", self.host, self.port)
        }
    }
}

/// Validated settings, ready to render as drop-ins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkSettings {
    interface: String,
    addressing: Addressing,
    dns: Vec<IpAddr>,
    proxy: Option<HttpProxy>,
}

impl NetworkSettings {
    /// Interface the settings apply to.
    #[must_use]
    pub fn interface(&self) -> &str {
        &self.interface
    }

    /// DHCP or static addressing.
    #[must_use]
    pub fn addressing(&self) -> Addressing {
        self.addressing
    }

    /// Static DNS servers, in order.
    #[must_use]
    pub fn dns(&self) -> &[IpAddr] {
        &self.dns
    }

    /// HTTP `CONNECT` proxy, if any.
    #[must_use]
    pub fn proxy(&self) -> Option<&HttpProxy> {
        self.proxy.as_ref()
    }

    /// Renders the `systemd-networkd` `.network` drop-in.
    #[must_use]
    pub fn render_network(&self) -> String {
        let mut out = String::from(MANAGED_HEADER);
        let _ = write!(out, "[Match]\nName={}\n\n[Network]\n", self.interface);
        match self.addressing {
            Addressing::Dhcp => out.push_str("DHCP=yes\n"),
            Addressing::Static { address, gateway } => {
                let _ = write!(out, "Address={address}\nGateway={gateway}\n");
            }
        }
        for server in &self.dns {
            let _ = writeln!(out, "DNS={server}");
        }
        if self.addressing == Addressing::Dhcp && !self.dns.is_empty() {
            out.push_str("\n[DHCPv4]\nUseDNS=no\n\n[IPv6AcceptRA]\nUseDNS=no\n");
        }
        out
    }

    /// Renders the proxy environment drop-in, or `None` without a proxy.
    #[must_use]
    pub fn render_proxy(&self) -> Option<String> {
        self.proxy.as_ref().map(|proxy| {
            format!(
                "{MANAGED_HEADER}[Service]\nEnvironment=\"HTTP_PROXY={proxy}\"\n\
                 Environment=\"HTTPS_PROXY={proxy}\"\nEnvironment=\"NO_PROXY={PROXY_BYPASS}\"\n"
            )
        })
    }

    /// Writes the drop-ins through `host`.
    ///
    /// The `.network` drop-in goes to `systemd-networkd`; the proxy drop-in
    /// goes to [`PROXY_UNIT`]'s drop-in directory and applies on the unit's
    /// next start. Both target paths are checked first, so a symbolic link aborts before
    /// any write. If the proxy step fails, the previous `.network` drop-in is
    /// put back.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::SymlinkRefused`] when a target is a symbolic link,
    /// and [`OsError::Io`] when a drop-in cannot be read or written.
    pub fn apply(&self, host: &dyn ApplianceHost) -> Result<(), OsError> {
        let network_name = network_dropin_name(&self.interface)?;
        let previous_network = existing(host.read_network_dropin(&network_name))?;
        existing(host.read_unit_dropin(PROXY_UNIT, PROXY_DROPIN_NAME))?;

        host.write_network_dropin(&network_name, self.render_network().as_bytes())?;
        let proxy_step = match self.render_proxy() {
            Some(body) => host.write_unit_dropin(PROXY_UNIT, PROXY_DROPIN_NAME, body.as_bytes()),
            None => host.remove_unit_dropin(PROXY_UNIT, PROXY_DROPIN_NAME),
        };
        if let Err(err) = proxy_step {
            let _ = match previous_network {
                Some(bytes) => host.write_network_dropin(&network_name, &bytes),
                None => host.remove_network_dropin(&network_name),
            };
            return Err(err);
        }
        Ok(())
    }
}

/// Returns the drop-in file name managed for `interface`.
///
/// # Errors
///
/// Returns [`OsError::InvalidValue`] when `interface` is not a valid name.
pub fn network_dropin_name(interface: &str) -> Result<String, OsError> {
    let interface = parse_interface(interface)?;
    Ok(format!("10-zetik-{interface}.network"))
}

/// Validates `form` and writes its drop-ins through `host`.
///
/// # Errors
///
/// Returns every error of [`NetworkForm::validate`], in which case nothing is
/// written, and every error of [`NetworkSettings::apply`].
pub fn apply_network_form(
    host: &dyn ApplianceHost,
    form: &NetworkForm,
) -> Result<NetworkSettings, OsError> {
    let settings = form.validate()?;
    settings.apply(host)?;
    Ok(settings)
}

/// Maps a missing drop-in to `None`.
fn existing(read: Result<Vec<u8>, OsError>) -> Result<Option<Vec<u8>>, OsError> {
    match read {
        Ok(bytes) => Ok(Some(bytes)),
        Err(OsError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn invalid(what: &'static str, reason: impl Into<String>) -> OsError {
    OsError::InvalidValue {
        what,
        reason: reason.into(),
    }
}

fn parse_interface(name: &str) -> Result<String, OsError> {
    if name.is_empty() {
        return Err(invalid("interface", "is required, for example eth0"));
    }
    if name.len() > MAX_INTERFACE_NAME_BYTES {
        return Err(invalid(
            "interface",
            format!("interface names are at most {MAX_INTERFACE_NAME_BYTES} bytes"),
        ));
    }
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    if !name.chars().all(allowed) || name.starts_with(['.', '-']) {
        return Err(invalid(
            "interface",
            "use letters, digits, '.', '_' or '-', starting with a letter or digit",
        ));
    }
    Ok(name.to_owned())
}

fn parse_static_address(text: &str) -> Result<IpCidr, OsError> {
    if text.is_empty() {
        return Err(invalid(
            "address",
            "is required in static mode, for example 192.168.1.10/24",
        ));
    }
    let Some((addr_text, prefix_text)) = text.split_once('/') else {
        return Err(invalid(
            "address",
            format!("`{text}` needs a prefix length, for example {text}/24"),
        ));
    };
    let addr: IpAddr = addr_text.parse().map_err(|_| {
        invalid(
            "address",
            format!("`{text}` is not valid CIDR notation; use 192.168.1.10/24 or 2001:db8::10/64"),
        )
    })?;
    let max_prefix = if addr.is_ipv4() { 32 } else { 128 };
    let family = if addr.is_ipv4() { "IPv4" } else { "IPv6" };
    let prefix = prefix_text
        .parse::<u8>()
        .ok()
        .filter(|p| (1..=max_prefix).contains(p))
        .ok_or_else(|| {
            invalid(
                "address",
                format!("the prefix length must be 1 to {max_prefix} for {family}"),
            )
        })?;
    let cidr = IpCidr { addr, prefix };
    check_assignable("address", addr)?;
    if let IpAddr::V4(ip) = addr {
        if ip.is_link_local() {
            return Err(invalid(
                "address",
                format!("{ip} is link-local (169.254.0.0/16); pick a routable address"),
            ));
        }
        if prefix <= 30 {
            let host_bits = u32::from(ip) & !v4_mask(prefix);
            let network = cidr.network();
            if host_bits == 0 {
                return Err(invalid(
                    "address",
                    format!("{ip} is the network address of {network}; pick a host address"),
                ));
            }
            if host_bits == !v4_mask(prefix) {
                return Err(invalid(
                    "address",
                    format!("{ip} is the broadcast address of {network}; pick a host address"),
                ));
            }
        }
    }
    Ok(cidr)
}

fn check_assignable(what: &'static str, addr: IpAddr) -> Result<(), OsError> {
    if addr.is_unspecified() {
        return Err(invalid(
            what,
            format!("{addr} is unspecified; enter a real address"),
        ));
    }
    if addr.is_loopback() {
        return Err(invalid(
            what,
            format!("{addr} is a loopback address and cannot be used on the network"),
        ));
    }
    if addr.is_multicast() {
        return Err(invalid(
            what,
            format!("{addr} is a multicast address; enter a unicast address"),
        ));
    }
    if let IpAddr::V4(ip) = addr
        && ip.is_broadcast()
    {
        return Err(invalid(
            what,
            format!("{ip} is the limited broadcast address"),
        ));
    }
    Ok(())
}

fn parse_gateway(text: &str, address: IpCidr) -> Result<IpAddr, OsError> {
    if text.is_empty() {
        return Err(invalid(
            "gateway",
            "is required in static mode, for example 192.168.1.1",
        ));
    }
    let gateway: IpAddr = text.parse().map_err(|_| {
        invalid(
            "gateway",
            format!("`{text}` is not an IPv4 or IPv6 address"),
        )
    })?;
    if gateway.is_ipv4() != address.addr.is_ipv4() {
        return Err(invalid(
            "gateway",
            format!("the gateway must be the same IP family as the address {address}"),
        ));
    }
    check_assignable("gateway", gateway)?;
    if gateway == address.addr {
        return Err(invalid(
            "gateway",
            "the gateway cannot be the interface's own address",
        ));
    }
    let link_local_v6 = matches!(gateway, IpAddr::V6(ip) if ip.is_unicast_link_local());
    if !link_local_v6 && !address.contains(gateway) {
        return Err(invalid(
            "gateway",
            format!(
                "{gateway} is outside {}; the gateway must be on the local subnet",
                address.network()
            ),
        ));
    }
    Ok(gateway)
}

fn parse_dns(text: &str) -> Result<Vec<IpAddr>, OsError> {
    let entries: Vec<&str> = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    if entries.len() > MAX_DNS_SERVERS {
        return Err(invalid(
            "dns",
            format!("at most {MAX_DNS_SERVERS} DNS servers are allowed"),
        ));
    }
    entries
        .into_iter()
        .map(|entry| {
            let ip: IpAddr = entry.parse().map_err(|_| {
                invalid(
                    "dns",
                    format!("`{entry}` is not an IP address; DNS servers must be numeric"),
                )
            })?;
            if ip.is_unspecified() || ip.is_multicast() {
                return Err(invalid(
                    "dns",
                    format!("{ip} cannot be used as a DNS server"),
                ));
            }
            Ok(ip)
        })
        .collect()
}

fn parse_proxy(text: &str) -> Result<Option<HttpProxy>, OsError> {
    if text.is_empty() {
        return Ok(None);
    }
    let Some(rest) = text.strip_prefix("http://") else {
        return Err(invalid(
            "proxy",
            "use an http:// URL such as http://proxy.example:3128 (HTTP CONNECT proxies only)",
        ));
    };
    if rest.contains('@') {
        return Err(invalid(
            "proxy",
            "proxy credentials are not supported; remove the user:password@ part",
        ));
    }
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.contains(['/', '?', '#']) {
        return Err(invalid(
            "proxy",
            "remove the path; a CONNECT proxy URL is http://host:port",
        ));
    }
    let (host, port_text) = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((host, after)) = bracketed.split_once(']') else {
            return Err(invalid("proxy", "close the IPv6 host with ']'"));
        };
        let Some(port) = after.strip_prefix(':') else {
            return Err(invalid(
                "proxy",
                "add the proxy port, for example http://[2001:db8::1]:3128",
            ));
        };
        if host.parse::<Ipv6Addr>().is_err() {
            return Err(invalid(
                "proxy",
                "the bracketed proxy host must be an IPv6 address",
            ));
        }
        (host, port)
    } else {
        let Some((host, port)) = authority.rsplit_once(':') else {
            return Err(invalid(
                "proxy",
                "add the proxy port, for example http://proxy.example:3128",
            ));
        };
        if host.parse::<Ipv4Addr>().is_err() && !is_dns_name(host) {
            return Err(invalid(
                "proxy",
                "the proxy host must be an IP address or a DNS name \
                 (labels of 1 to 63 letters, digits or '-')",
            ));
        }
        (host, port)
    };
    let port = port_text
        .parse::<u16>()
        .ok()
        .filter(|p| *p != 0)
        .ok_or_else(|| invalid("proxy", "the proxy port must be 1 to 65535"))?;
    Ok(Some(HttpProxy {
        host: host.to_ascii_lowercase(),
        port,
    }))
}

fn is_dns_name(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= MAX_DNS_NAME_BYTES
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= MAX_DNS_LABEL_BYTES
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

fn v4_mask(prefix: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0)
}

fn v6_mask(prefix: u8) -> u128 {
    u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0)
}

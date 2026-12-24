//! Windows Defender Firewall rules for the engine's stream ports and the Host's link port:
//! inbound, from the local subnet, on every profile, each for its own program where it is
//! known: the engine's ports for `sunshine.exe`, the link port and mDNS for
//! `pyrovision-host.exe`.
//! Pyrovision works on a Public network as on a Private one, so nobody has to change the
//! network's category. It never changes that category, or an allow rule that isn't ours.
//!
//! The check reads the rules and the firewall's profiles with `Get-NetFirewallRule` and
//! `Get-NetFirewallProfile` as JSON (enum names, the same in every Windows language), not
//! `netsh`'s translated listing. The fix is one PowerShell script, run elevated, and the
//! command Health shows is that same script.
//!
//! The engine's installer makes the same stream rules for the default port with this code, and
//! the fix opens a port the running engine reports it has moved to. With no engine installed the engine's ports aren't asked for at all: a rule for
//! them would be for any program (there is no `sunshine.exe` to name).
//!
//! Blocking rules beat allowing ones. Windows' "allow this app" prompt, cancelled, makes
//! blocking rules for the Host's program on the network's profile ("Query User" rules): they
//! keep devices out whatever our rules say. The check names every enabled blocking rule for
//! our programs (or for any program on our ports) on the networks this PC is on; the fix
//! removes only Windows' own prompt rules for our programs, never one the user made.
//! The prompt's Allow ("Allow access") rules are removed too: they open our program on any
//! port from any address. "Our programs" includes where older versions put them
//! ([`LEGACY_PROGRAMS`]), whose prompt rules outlive the upgrade (VM report 0019).
//!
//! What Windows refuses unelevated is collected (`-ErrorVariable`; `SilentlyContinue` alone
//! hides "Access denied"): a check that couldn't read the rules says so and is never OK.
//!
//! Rules are read from and written to the local `PersistentStore` (not Group Policy's).
//! The Host runs unelevated, where `-All` on the port, address and interface filters is
//! denied: those come from each rule's string in the registry ([`from_store`]).
//!
//! The logic is here so it is compiled and tested on every OS; `windows.rs` runs the
//! scripts.

use super::command::ps_quote as q;
use super::{FirewallReport, PortRule, Proto, ENGINE_TCP_PORTS};
use serde_json::Value;

/// The engine's TCP ports.
pub const RULE_TCP: &str = "Pyrovision stream TCP";
/// The engine's UDP ports.
pub const RULE_UDP: &str = "Pyrovision stream UDP";
/// The Host's link port.
pub const RULE_LINK: &str = "Pyrovision Host link";
/// The Host's mDNS answers (`mdns.rs`). Windows' own mDNS rules are for its DNS service only,
/// so nothing else lets this socket hear a device's search, and without a rule binding it
/// raises Windows' firewall prompt (VM report 2026-11-05-0015).
pub const RULE_DISCOVERY: &str = "Pyrovision Host discovery";
/// The mDNS port.
pub const MDNS_PORT: u16 = 5353;
/// Rules of older versions, none on every profile: the fix removes them. New names replace
/// them because the engine's installer (WiX) leaves an existing rule of a name as it is.
pub const OLD_RULES: [&str; 7] = [
    "PyrovisionEngine",
    "Pyrovision TCP",
    "Pyrovision UDP",
    "Pyrovision Engine (Private)",
    "Pyrovision Engine (Domain)",
    "Pyrovision Engine Service (Private)",
    "Pyrovision Engine Service (Domain)",
];
/// The engine's default base port, which its other ports are offsets from.
pub const DEFAULT_BASE_PORT: u16 = 47989;

/// The one filter for the blocking rules that can keep the Host out: enabled and inbound.
/// The check lists them; which ones are for the Host's program or its link port, and on
/// this PC's networks, is decided in [`evaluate`].
pub fn block_filter() -> &'static str {
    "[string]$_.Enabled -eq 'True' -and [string]$_.Direction -eq 'Inbound' -and [string]$_.Action -eq 'Block'"
}

/// The one filter for Windows' own blocking rules among those: the ones its firewall
/// prompt makes when it is cancelled (rule ids `TCP Query User{…}<path>` and
/// `UDP Query User{…}<path>`). The check finds them for the Host's program and the fix
/// removes them with this same filter; a rule the user made is never touched.
pub fn query_user_block_filter() -> String {
    format!(
        "{} -and [string]$_.Name -match '^(TCP|UDP) Query User\\{{'",
        block_filter()
    )
}

/// Every rule Windows' firewall prompt made for one of our programs, Allow (the user pressed
/// Allow) or Block (cancelled): their ids are `TCP Query User{…}` and `UDP Query User{…}`. An
/// Allow one opens our program on any port from any address on that profile, broader than our
/// own rules, so the fix and the uninstall remove them all, never a rule the user made (VM
/// report 0019).
pub fn query_user_rule_filter() -> &'static str {
    "[string]$_.Name -match '^(TCP|UDP) Query User\\{'"
}

/// The prompt's enabled Allow rules among them, which make Health not OK (a disabled one opens
/// nothing; the fix still removes it with [`query_user_rule_filter`]).
pub fn query_user_allow_filter() -> String {
    format!(
        "[string]$_.Enabled -eq 'True' -and [string]$_.Action -eq 'Allow' -and {}",
        query_user_rule_filter()
    )
}

/// A rule as the Host wants it.
#[derive(Debug, Clone, PartialEq)]
pub struct WantRule {
    pub name: &'static str,
    pub proto: Proto,
    pub ports: Vec<PortRule>,
    /// The program it is for; `None`: any program (the engine's isn't found).
    pub program: Option<String>,
}

/// The rules for the required ports `rules`: the engine's TCP and UDP ports for `engine_exe`,
/// moved with the `base_port` the running engine reports (its ports are offsets from that), any other TCP port
/// (the link), with mDNS beside it, for `host_exe`. Rules without a port are left out, and so is any without its program: no rule is ever for any program, so with no
/// engine installed its ports aren't opened (its installer adds its own).
pub fn wanted(
    rules: &[PortRule],
    engine_exe: Option<&str>,
    host_exe: Option<&str>,
    base_port: u16,
) -> Vec<WantRule> {
    let pick =
        |f: &dyn Fn(&PortRule) -> bool| rules.iter().filter(|r| f(r)).copied().collect::<Vec<_>>();
    let engine_tcp = |r: &PortRule| r.proto == Proto::Tcp && ENGINE_TCP_PORTS.contains(&r.from);
    let moved = |r: PortRule| {
        let by = i32::from(base_port) - i32::from(DEFAULT_BASE_PORT);
        let at = |p: u16| u16::try_from(i32::from(p) + by).unwrap_or(p);
        PortRule {
            from: at(r.from),
            to: at(r.to),
            ..r
        }
    };
    let mut v = vec![];
    if let Some(engine) = engine_exe {
        v.push(WantRule {
            name: RULE_TCP,
            proto: Proto::Tcp,
            ports: pick(&engine_tcp).into_iter().map(moved).collect(),
            program: Some(engine.to_string()),
        });
        v.push(WantRule {
            name: RULE_UDP,
            proto: Proto::Udp,
            ports: pick(&|r| r.proto == Proto::Udp)
                .into_iter()
                .map(moved)
                .collect(),
            program: Some(engine.to_string()),
        });
    }
    if host_exe.is_some() {
        v.push(WantRule {
            name: RULE_LINK,
            proto: Proto::Tcp,
            ports: pick(&|r| r.proto == Proto::Tcp && !engine_tcp(r)),
            program: host_exe.map(str::to_string),
        });
        if rules
            .iter()
            .any(|r| r.proto == Proto::Tcp && !engine_tcp(r))
        {
            v.push(WantRule {
                name: RULE_DISCOVERY,
                proto: Proto::Udp,
                ports: vec![PortRule::udp(MDNS_PORT, MDNS_PORT)],
                program: host_exe.map(str::to_string),
            });
        }
    }
    v.into_iter().filter(|w| !w.ports.is_empty()).collect()
}

fn port_text(r: &PortRule) -> String {
    if r.from == r.to {
        r.from.to_string()
    } else {
        format!("{}-{}", r.from, r.to)
    }
}

fn proto_text(p: Proto) -> &'static str {
    match p {
        Proto::Tcp => "TCP",
        Proto::Udp => "UDP",
    }
}

/// The script that reads what the check needs, as one line of JSON: our rules (each with
/// its ports, program and remote addresses), the blocking rules (each with its program,
/// ports and other conditions, and whether it is one of Windows' prompt rules for our
/// programs `exes`, which the fix removes), the firewall's profiles as they apply (Group
/// Policy included) and the categories of the networks this PC is on.
///
/// Every rule and the application filters are read once (`-All`) and joined by `InstanceID`
/// (a filter's is its rule's): a lookup by name or program, or a filter read per rule
/// (`$r | Get-NetFirewallPortFilter`), goes through all of the PC's rules each time, 8-11 s
/// in all on a PC with 475 (VM report 2026-11-03-0010). The filters only blocking rules
/// need (service, users) are read only when there are any.
///
/// Port, address and interface filters are denied to `-All` unelevated (VM report 0014), so
/// a rule's come with it as `store`, its string in the registry ([`from_store`]). With no
/// string (the key is unreadable), those filters are read per rule, which is allowed.
pub fn check_script(exes: &[&str]) -> String {
    let names = [RULE_TCP, RULE_UDP, RULE_LINK, RULE_DISCOVERY]
        .iter()
        .chain(OLD_RULES.iter())
        .map(|n| q(n))
        .collect::<Vec<_>>()
        .join(",");
    let ours = exes_list(exes);
    format!(
        "$ErrorActionPreference = 'SilentlyContinue'
function ById($filters) {{ $h = @{{}}; foreach ($f in $filters) {{ $h[[string]$f.InstanceID] = $f }}; $h }}
function Raw($id) {{ if ($store) {{ [string]$store.GetValue($id) }} }}
$store = Get-Item -LiteralPath '{STORE_KEY}'
$all = @(Get-NetFirewallRule -PolicyStore PersistentStore -ErrorVariable rulesErr)
$apps = ById (Get-NetFirewallApplicationFilter -All -PolicyStore PersistentStore -ErrorVariable appsErr)
{prog}
$unread = $(if ($rulesErr.Count) {{ [string]$rulesErr[0] }} elseif ($appsErr.Count -and -not $store) {{ [string]$appsErr[0] }} else {{ '' }})
$names = @({names})
$rules = @(foreach ($r in $all) {{ $n = @($names -eq [string]$r.DisplayName); if ($n.Count) {{
  $id = [string]$r.InstanceID; $a = $apps[$id]; $raw = Raw $id; $p = $null; $s = $null
  if (-not $raw) {{ $p = $r | Get-NetFirewallPortFilter; $s = $r | Get-NetFirewallAddressFilter }}
  [pscustomobject]@{{ name = $n[0]; store = $raw; enabled = [string]$r.Enabled; direction = [string]$r.Direction; action = [string]$r.Action; profile = [string]$r.Profile; protocol = [string]$p.Protocol; ports = (@($p.LocalPort) -join ','); program = (Prog $id); remote = (@($s.RemoteAddress) -join ',') }}
}} }})
$ourExes = @({ours})
$legacyExes = {legacy}
$ourRules = @(if ($ourExes.Count) {{ $all | Where-Object {{ {OUR_RULE_FILTER} }} }})
$queryUser = @($ourRules | Where-Object {{ {query_user} }} | ForEach-Object {{ [string]$_.Name }})
$blockRules = @($all | Where-Object {{ {block} }})
if ($blockRules.Count) {{
  $services = ById (Get-NetFirewallServiceFilter -All -PolicyStore PersistentStore)
  $users = ById (Get-NetFirewallSecurityFilter -All -PolicyStore PersistentStore)
}}
$blocks = @(foreach ($r in $blockRules) {{
  $id = [string]$r.InstanceID; $a = $apps[$id]; $v = $services[$id]; $u = $users[$id]; $raw = Raw $id; $p = $null; $s = $null; $i = $null
  if (-not $raw) {{ $p = $r | Get-NetFirewallPortFilter; $s = $r | Get-NetFirewallAddressFilter; $i = $r | Get-NetFirewallInterfaceTypeFilter }}
  [pscustomobject]@{{ name = [string]$r.DisplayName; store = $raw; profile = [string]$r.Profile; protocol = [string]$p.Protocol; ports = (@($p.LocalPort) -join ','); remote_ports = (@($p.RemotePort) -join ','); program = (Prog $id); package = [string]$a.Package; remote = (@($s.RemoteAddress) -join ','); local = (@($s.LocalAddress) -join ','); interface = [string]$i.InterfaceType; service = [string]$v.Service; local_user = [string]$u.LocalUser; remote_user = [string]$u.RemoteUser; remote_machine = [string]$u.RemoteMachine; windows = ($queryUser -contains [string]$r.Name) }}
}})
$active = @(Get-NetFirewallProfile -PolicyStore ActiveStore)
if (-not $active.Count) {{ $active = @(Get-NetFirewallProfile) }}
$profiles = @($active | ForEach-Object {{ [pscustomobject]@{{ name = [string]$_.Name; enabled = [string]$_.Enabled; allow_inbound = [string]$_.AllowInboundRules; allow_local = [string]$_.AllowLocalFirewallRules }} }})
$networks = @(Get-NetConnectionProfile | ForEach-Object {{ [string]$_.NetworkCategory }})
$promptAllows = @($ourRules | Where-Object {{ {query_allow} }} | ForEach-Object {{ [string]$_.DisplayName }})
ConvertTo-Json -Compress -Depth 4 -InputObject @{{ rules = $rules; blocks = $blocks; profiles = $profiles; networks = $networks; prompt_allows = $promptAllows; unread = $unread }}",
        prog = PROGRAM_FN,
        legacy = q(LEGACY_PROGRAMS),
        query_user = query_user_block_filter(),
        query_allow = query_user_allow_filter(),
        block = block_filter(),
    )
}

/// The elevated script that (re)creates `wants`, each rule whole (any older rule of that name
/// goes first, so it can run again), then removes Windows' own blocking prompt rules for our
/// programs `exes` (when `query_user_blocks`; [`query_user_block_filter`]) and the older rules
/// named in `stale`. Older rules go last: if something fails, a PC they still serve keeps them.
pub fn fix_script(
    wants: &[WantRule],
    exes: &[&str],
    query_user_blocks: bool,
    stale: &[&str],
) -> String {
    let mut lines = vec![];
    for w in wants {
        lines.push(format!(
            "Remove-NetFirewallRule -DisplayName {} -PolicyStore PersistentStore -ErrorAction SilentlyContinue",
            q(w.name)
        ));
        let ports = w
            .ports
            .iter()
            .map(|r| q(&port_text(r)))
            .collect::<Vec<_>>()
            .join(",");
        let program = w
            .program
            .as_deref()
            .map(|p| format!(" -Program {}", q(p)))
            .unwrap_or_default();
        lines.push(format!(
            "New-NetFirewallRule -DisplayName {} -PolicyStore PersistentStore -Direction Inbound -Action Allow -Protocol {} -LocalPort {ports} -RemoteAddress LocalSubnet -Profile Any{program} | Out-Null",
            q(w.name),
            proto_text(w.proto),
        ));
    }
    if query_user_blocks && !exes.is_empty() {
        lines.push(our_rules_script(exes));
        lines.push(format!(
            "$ourRules | Where-Object {{ {} }} | Remove-NetFirewallRule",
            query_user_rule_filter()
        ));
    }
    for n in stale {
        lines.push(format!(
            "Remove-NetFirewallRule -DisplayName {} -PolicyStore PersistentStore -ErrorAction SilentlyContinue",
            q(n)
        ));
    }
    lines.join("\n")
}

/// The uninstall's script (`pyrovision --admin firewall-remove`): every rule of ours by name,
/// the current ones and older versions', and Windows' own prompt rules, Allow or Block, for our
/// programs `exes` and older versions' ([`query_user_rule_filter`], [`LEGACY_PROGRAMS`]). Never
/// a rule the user made for them.
pub fn remove_script(exes: &[&str]) -> String {
    let mut lines: Vec<String> = [RULE_TCP, RULE_UDP, RULE_LINK, RULE_DISCOVERY]
        .iter()
        .chain(OLD_RULES.iter())
        .map(|n| {
            format!(
                "Remove-NetFirewallRule -DisplayName {} -PolicyStore PersistentStore -ErrorAction SilentlyContinue",
                q(n)
            )
        })
        .collect();
    if !exes.is_empty() {
        lines.push(our_rules_script(exes));
        lines.push(format!(
            "$ourRules | Where-Object {{ {} }} | Remove-NetFirewallRule",
            query_user_rule_filter()
        ));
    }
    lines.join("\n")
}

/// Our programs as a PowerShell list's items.
fn exes_list(exes: &[&str]) -> String {
    exes.iter().map(|e| q(e)).collect::<Vec<_>>().join(",")
}

/// The one test for a rule of one of our programs, in the check and the fix: its program
/// ([`PROGRAM_FN`]) is one of `$ourExes`, compared as text (any case), or one of our programs
/// before 0.2.0 ([`LEGACY_PROGRAMS`]). Not `Get-NetFirewallApplicationFilter -Program`, which
/// matches wildcards: a `[` or `]` in the path would make the check and the fix pick different
/// rules.
pub const OUR_RULE_FILTER: &str =
    "($ourExes -contains (Prog ([string]$_.InstanceID))) -or ((Prog ([string]$_.InstanceID)) -match $legacyExes)";

/// A rule's program by its `InstanceID`: its application filter (`$apps`), else the `App=` of
/// its string in the registry (`$store`, readable unelevated: if Windows refuses `-All` on the
/// application filters too, the check still sees which program a rule is for), with
/// environment variables expanded.
pub const PROGRAM_FN: &str = "function Prog($id) { $p = [string]$apps[$id].Program; if (-not $p -and $store) { if ([string]$store.GetValue($id) -match '\\|App=([^|]*)') { $p = $Matches[1] } }; if ($p -match '%') { $p = [Environment]::ExpandEnvironmentVariables($p) }; $p }";

/// Our programs before 0.2.0, wherever an older install put them, as a PowerShell regular
/// expression (`-match`, any case): the separate Host (Tauri's NSIS, per machine under
/// `Program Files\Pyrovision Host` or per user under `%LOCALAPPDATA%\Pyrovision Host`) and the
/// engine in `Pyrovision\Engine` (r18-r24). Windows' prompt rules for them outlive the
/// programs: an Allow one the e21 Host's prompt made stayed after the upgrade, any port from
/// any address, while Health said OK (VM report 0019). Only Windows' prompt rules are ever
/// removed by program, so this never reaches a rule the user made.
pub const LEGACY_PROGRAMS: &str = r"\\Pyrovision Host\\pyrovision(-host)?\.exe$|\\Pyrovision\\Engine\\(sunshine|pyrovision-engine)\.exe$";

/// The fix's `$ourRules`: the rules [`OUR_RULE_FILTER`] picks for `exes`, read once.
fn our_rules_script(exes: &[&str]) -> String {
    format!(
        "$ourExes = @({})
$legacyExes = {}
$store = Get-Item -LiteralPath '{STORE_KEY}' -ErrorAction SilentlyContinue
$apps = @{{}}; foreach ($f in @(Get-NetFirewallApplicationFilter -All -PolicyStore PersistentStore -ErrorAction SilentlyContinue)) {{ $apps[[string]$f.InstanceID] = $f }}
{PROGRAM_FN}
$ourRules = @(Get-NetFirewallRule -PolicyStore PersistentStore -ErrorAction SilentlyContinue | Where-Object {{ {OUR_RULE_FILTER} }})",
        exes_list(exes),
        q(LEGACY_PROGRAMS)
    )
}

/// Windows' persistent firewall rules: one value per rule, its id the name, its data the
/// rule string of [MS-GPFAS] 2.2.2. Readable unelevated.
const STORE_KEY: &str =
    r"HKLM:\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";

/// A rule string's values under the keys `key` picks, without repeats (any case), as one
/// comma list; no value: "Any", as the filters read it.
fn store_list(fields: &[(&str, &str)], key: impl Fn(&str) -> bool) -> String {
    let mut seen: Vec<&str> = vec![];
    for (k, v) in fields {
        if key(k) && !seen.iter().any(|s| s.eq_ignore_ascii_case(v)) {
            seen.push(v);
        }
    }
    if seen.is_empty() {
        "Any".into()
    } else {
        seen.join(",")
    }
}

/// A rule string's addresses, as an address filter reads them: only one family's local
/// subnet is "LocalSubnet4" or "LocalSubnet6". Keyword addresses are under further keys of
/// the family (`RA42`, `RA43`...).
fn store_addresses(fields: &[(&str, &str)], v4: &str, v6: &str) -> String {
    let list = store_list(fields, |k| k.starts_with(v4) || k.starts_with(v6));
    let has = |family: &str| fields.iter().any(|(k, _)| k.starts_with(family));
    if !list.eq_ignore_ascii_case("LocalSubnet") || (has(v4) && has(v6)) {
        list
    } else if has(v4) {
        "LocalSubnet4".into()
    } else {
        "LocalSubnet6".into()
    }
}

/// Fills a rule's filter fields from its `store` string, in the shape the filters read:
/// `v2.33|Action=Allow|Dir=In|Protocol=6|LPort=47970|RA4=LocalSubnet|RA6=LocalSubnet|...`.
/// A key repeats per value, and one that's absent means any. Named ports are also under
/// `LPort2_10` and the like (ranges too).
fn from_store(rule: &mut Value) {
    let Some(raw) = rule["store"].as_str().filter(|s| !s.is_empty()) else {
        return;
    };
    let fields: Vec<(&str, &str)> = raw.split('|').filter_map(|f| f.split_once('=')).collect();
    let port = |name: &'static str| {
        store_list(&fields, move |k| {
            k.strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with("2_"))
        })
    };
    let protocol = match store_list(&fields, |k| k == "Protocol").as_str() {
        "6" => "TCP".to_string(),
        "17" => "UDP".to_string(),
        other => other.to_string(),
    };
    let filled = [
        ("protocol", protocol),
        ("ports", port("LPort")),
        ("remote_ports", port("RPort")),
        ("remote", store_addresses(&fields, "RA4", "RA6")),
        ("local", store_addresses(&fields, "LA4", "LA6")),
        ("interface", store_list(&fields, |k| k == "IFType")),
    ];
    if let Some(r) = rule.as_object_mut() {
        for (k, v) in filled {
            r.insert(k.into(), v.into());
        }
    }
}

/// A JSON value as a list: PowerShell writes a one-element array as the element, and an
/// empty one as nothing at all.
fn items(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().collect(),
        Value::Null => vec![],
        other => vec![other],
    }
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("").trim()
}

/// A port list as a set: "47984,47989" and "47989, 47984" are the same.
fn port_set(list: &str) -> Vec<String> {
    let mut v: Vec<String> = list
        .split(',')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    v.sort();
    v
}

/// Whether a rule read from Windows applies on every profile.
fn on_every_profile(have: &Value) -> bool {
    let profile = text(have, "profile").to_ascii_lowercase();
    profile == "any"
        || profile == "all"
        || ["domain", "private", "public"]
            .iter()
            .all(|p| profile.contains(p))
}

/// The firewall profile of a network's category (`NetworkCategory`: Public, Private,
/// DomainAuthenticated).
fn profile_of_category(category: &str) -> &'static str {
    let c = category.to_ascii_lowercase();
    if c.contains("domain") {
        "domain"
    } else if c.contains("private") {
        "private"
    } else {
        "public"
    }
}

/// Whether one rule read from Windows is what `want` asks for.
fn rule_ok(have: &Value, want: &WantRule, ports_known: bool) -> bool {
    let program_ok = match &want.program {
        Some(p) => text(have, "program").eq_ignore_ascii_case(p),
        None => true,
    };
    let want_ports = port_set(
        &want
            .ports
            .iter()
            .map(port_text)
            .collect::<Vec<_>>()
            .join(","),
    );
    text(have, "enabled") == "True"
        && text(have, "direction") == "Inbound"
        && text(have, "action") == "Allow"
        && text(have, "protocol").eq_ignore_ascii_case(proto_text(want.proto))
        && (!ports_known || port_set(text(have, "ports")) == want_ports)
        && text(have, "remote").eq_ignore_ascii_case("LocalSubnet")
        && on_every_profile(have)
        && program_ok
}

/// Whether a port list read from Windows ("47970", "47000-48000", "Any" or empty) covers
/// `port`.
fn ports_cover(list: &str, port: u16) -> bool {
    let list = list.trim();
    if list.is_empty() || list.eq_ignore_ascii_case("Any") {
        return true;
    }
    list.split(',')
        .map(str::trim)
        .any(|p| match p.split_once('-') {
            Some((a, b)) => matches!(
                (a.trim().parse::<u16>(), b.trim().parse::<u16>()),
                (Ok(a), Ok(b)) if a <= port && port <= b
            ),
            None => p.parse::<u16>() == Ok(port),
        })
}

/// How a blocking rule read from Windows (already enabled, inbound, on a profile in use)
/// stands in the Host's way.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Blocking {
    No,
    /// For one of our programs, whatever the port, or for any program on one of our ports,
    /// with no other condition: devices on the network can't reach us.
    Yes,
    /// The same, but only for some remote or local addresses, remote ports, interfaces,
    /// services, packages or users and machines (its security filter): it may or may not
    /// keep devices out, so it is named, never Failing or fixed.
    Maybe,
    /// For any program on the mDNS port only: devices can't find this PC by themselves, but
    /// can still connect by address. Named, never Failing or fixed.
    Discovery,
}

/// Whether a condition read from Windows is unset ("Any", or nothing).
fn any(v: &str) -> bool {
    v.is_empty() || v.eq_ignore_ascii_case("Any") || v == "*"
}

/// Whether a blocking rule's protocol and ports cover one of `wants`' ports.
fn covers_a_port(b: &Value, wants: &[WantRule]) -> bool {
    let proto = text(b, "protocol");
    wants.iter().any(|w| {
        (any(proto) || proto.eq_ignore_ascii_case(proto_text(w.proto)))
            && w.ports
                .iter()
                .any(|p| (p.from..=p.to).any(|port| ports_cover(text(b, "ports"), port)))
    })
}

fn blocks_us(b: &Value, wants: &[WantRule]) -> Blocking {
    let program = text(b, "program");
    let (search, rest): (Vec<WantRule>, Vec<WantRule>) = wants
        .iter()
        .cloned()
        .partition(|w| w.name == RULE_DISCOVERY);
    // On the mDNS port alone. For our program on any port (Windows' prompt rules) it's a block
    let only_discovery = covers_a_port(b, &search)
        && !covers_a_port(b, &rest)
        && (any(program) || !any(text(b, "ports")));
    let applies = if any(program) {
        only_discovery || covers_a_port(b, &rest)
    } else {
        wants
            .iter()
            .filter_map(|w| w.program.as_deref())
            .any(|p| program.eq_ignore_ascii_case(p))
    };
    if !applies {
        return Blocking::No;
    }
    // The local subnet is where the devices are: as good as any remote address
    let remote = text(b, "remote");
    let subnet = ["LocalSubnet", "LocalSubnet4", "LocalSubnet6"]
        .iter()
        .any(|s| remote.eq_ignore_ascii_case(s));
    let unconditional = (any(remote) || subnet)
        && [
            "local",
            "interface",
            "service",
            "package",
            "remote_ports",
            "local_user",
            "remote_user",
            "remote_machine",
        ]
        .iter()
        .all(|k| any(text(b, k)));
    if unconditional && only_discovery {
        Blocking::Discovery
    } else if unconditional {
        Blocking::Yes
    } else {
        Blocking::Maybe
    }
}

/// Rule names for a sentence, each in quotes, without repeats (Windows' prompt makes two
/// rules of one name, TCP and UDP).
fn quoted(names: &[&str]) -> String {
    let mut seen: Vec<&str> = vec![];
    for n in names {
        if !seen.contains(n) {
            seen.push(n);
        }
    }
    seen.iter()
        .map(|n| format!("\u{201c}{n}\u{201d}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the check found.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub report: FirewallReport,
    /// The rules to (re)create.
    pub fix: Vec<WantRule>,
    /// The blocking rules that keep devices out on this PC's networks, by name.
    pub blocks: Vec<String>,
    /// Some of them are Windows' own prompt rules for our programs, which the fix removes.
    pub query_user_blocks: bool,
    /// Blocking rules that may keep devices out (with conditions on addresses, interfaces,
    /// services or packages, or only on some of this PC's networks), by name: a warning,
    /// never fixed.
    pub maybe_blocks: Vec<String>,
    /// Rules of older versions: the fix removes them.
    pub stale: Vec<&'static str>,
}

/// The check's verdict from the check script's JSON (`state`; unreadable: a warning, as for
/// rules Windows doesn't list).
pub fn evaluate(wants: &[WantRule], state: &str) -> Verdict {
    evaluate_with(wants, state, true)
}

/// [`evaluate`] with the engine not saying which port it uses. Its rules may be for a port it
/// moved to, so one that's there isn't replaced, whatever its ports, and they aren't called open.
pub fn evaluate_port_unknown(wants: &[WantRule], state: &str) -> Verdict {
    evaluate_with(wants, state, false)
}

fn evaluate_with(wants: &[WantRule], state: &str, engine_port_known: bool) -> Verdict {
    let mut state = match serde_json::from_str::<serde_json::Map<String, Value>>(state.trim()) {
        Ok(state) => Value::Object(state),
        Err(e) => serde_json::json!({ "unread": e.to_string() }),
    };
    for key in ["rules", "blocks"] {
        match state.get_mut(key) {
            Some(Value::Array(list)) => list.iter_mut().for_each(from_store),
            Some(one) => from_store(one),
            None => {}
        }
    }
    let profiles = items(&state["profiles"]);
    // The profiles of the networks this PC is on (none read: any of them may be), without
    // any the firewall is off for
    let known: Vec<&'static str> = items(&state["networks"])
        .iter()
        .filter_map(|n| n.as_str())
        .map(profile_of_category)
        .collect();
    let on = |u: &&'static str| {
        !profiles
            .iter()
            .any(|p| text(p, "name").eq_ignore_ascii_case(u) && text(p, "enabled") == "False")
    };
    let in_use: Vec<&'static str> = if known.is_empty() {
        vec!["domain", "private", "public"]
    } else {
        known.clone()
    }
    .into_iter()
    .filter(|u| on(u))
    .collect();
    // Off where it matters: nothing blocks the ports
    if in_use.is_empty() {
        return Verdict {
            report: FirewallReport {
                ok: true,
                detail: "Windows Firewall is off, so nothing blocks the ports.".into(),
                missing: vec![],
                fix_command: None,
                warning: false,
                blocks_all: false,
            },
            fix: vec![],
            blocks: vec![],
            query_user_blocks: false,
            maybe_blocks: vec![],
            stale: vec![],
        };
    }
    // Windows refused to list the rules, or which programs they are for (and the registry's
    // copy couldn't be read either): nothing below would be true. Unknown, so a warning that
    // keeps the fix, which checks again with administrator rights, where both can be read
    let unread = text(&state, "unread");
    if !unread.is_empty() {
        let mut exes: Vec<&str> = wants.iter().filter_map(|w| w.program.as_deref()).collect();
        exes.dedup();
        return Verdict {
            report: FirewallReport {
                ok: true,
                detail: format!(
                    "Couldn't read the firewall rules (Windows said: {unread}). Select “Open the \
                     ports to the LAN” to check them as administrator."
                ),
                missing: vec![],
                fix_command: Some(fix_script(wants, &exes, !exes.is_empty(), &OLD_RULES)),
                warning: true,
                blocks_all: false,
            },
            fix: wants.to_vec(),
            blocks: vec![],
            query_user_blocks: !exes.is_empty(),
            maybe_blocks: vec![],
            stale: vec![],
        };
    }
    let covers = |profile: &str, u: &str| {
        let p = profile.to_ascii_lowercase();
        p.is_empty() || p == "any" || p == "all" || p.contains(u)
    };
    let profile_in_use = |profile: &str| in_use.iter().any(|u| covers(profile, u));
    // On every network this PC is on, or only some (a Public virtual adapter next to a
    // Private LAN): the second may not matter, so it is never Failing
    // A known network with the firewall off is one that nothing here applies to, so that holds
    // for it too
    let every_network_on = in_use.len() == known.len() || known.is_empty();
    let on_all_in_use =
        |profile: &str| every_network_on && in_use.iter().all(|u| covers(profile, u));
    let profile_says = |key: &str| -> Vec<&str> {
        in_use
            .iter()
            .copied()
            .filter(|u| {
                profiles
                    .iter()
                    .any(|p| text(p, "name").eq_ignore_ascii_case(u) && text(p, key) == "False")
            })
            .collect()
    };
    // Windows ignores every allow rule: "Block all incoming connections" (the user's setting)
    // or a policy that ignores local rules. Neither is ours to change
    let block_all = profile_says("allow_inbound");
    let policy = profile_says("allow_local");
    let refused = every_network_on
        && in_use
            .iter()
            .all(|u| block_all.contains(u) || policy.contains(u));
    // Which network a setting or rule covers, in the sentences below
    let some_networks = if known.is_empty() {
        "on some networks"
    } else {
        "on one of this PC's networks"
    };
    let rules = items(&state["rules"]);
    let fix: Vec<WantRule> = wants
        .iter()
        .filter(|w| {
            let mine: Vec<&&Value> = rules.iter().filter(|r| text(r, "name") == w.name).collect();
            let ports_known = engine_port_known || !matches!(w.name, RULE_TCP | RULE_UDP);
            mine.is_empty() || !mine.iter().all(|r| rule_ok(r, w, ports_known))
        })
        .cloned()
        .collect();
    // Blocking rules beat ours: Windows' own prompt rules (the fix removes them) and any
    // other, the user's (named, left alone)
    let all_blocks: Vec<&Value> = items(&state["blocks"])
        .into_iter()
        .filter(|b| profile_in_use(text(b, "profile")))
        .collect();
    // Windows' own prompt rules go wherever they are. The user's only fail when they cover
    // every network here; on some, they are named and the rest may work
    let windows_rule = |b: &Value| b["windows"].as_bool() == Some(true);
    let blocking: Vec<&Value> = all_blocks
        .iter()
        .copied()
        .filter(|b| {
            blocks_us(b, wants) == Blocking::Yes
                && (windows_rule(b) || on_all_in_use(text(b, "profile")))
        })
        .collect();
    let partial: Vec<&str> = all_blocks
        .iter()
        .filter(|b| {
            blocks_us(b, wants) == Blocking::Yes
                && !windows_rule(b)
                && !on_all_in_use(text(b, "profile"))
        })
        .map(|b| text(b, "name"))
        .collect();
    let maybe: Vec<&str> = all_blocks
        .iter()
        .filter(|b| blocks_us(b, wants) == Blocking::Maybe)
        .map(|b| text(b, "name"))
        .collect();
    let no_search: Vec<&str> = all_blocks
        .iter()
        .filter(|b| blocks_us(b, wants) == Blocking::Discovery)
        .map(|b| text(b, "name"))
        .collect();
    let stale: Vec<&'static str> = OLD_RULES
        .into_iter()
        .filter(|n| rules.iter().any(|r| text(r, "name") == *n))
        .collect();
    let mut exes: Vec<&str> = wants.iter().filter_map(|w| w.program.as_deref()).collect();
    exes.dedup();
    let windows_blocks: Vec<&str> = blocking
        .iter()
        .filter(|b| b["windows"].as_bool() == Some(true))
        .map(|b| text(b, "name"))
        .collect();
    let user_blocks: Vec<&str> = blocking
        .iter()
        .filter(|b| b["windows"].as_bool() != Some(true))
        .map(|b| text(b, "name"))
        .collect();
    // Windows' prompt's Allow rules for our programs (any port, any address): stale, removed
    let prompt_allows: Vec<&str> = items(&state["prompt_allows"])
        .into_iter()
        .filter_map(|v| v.as_str())
        .collect();
    let query_user_blocks =
        (!windows_blocks.is_empty() || !prompt_allows.is_empty()) && !exes.is_empty();
    let ok = fix.is_empty()
        && blocking.is_empty()
        && stale.is_empty()
        && prompt_allows.is_empty()
        && !refused;
    // A block on the Host's program or the link port alone leaves the devices paired with a code
    let stream: Vec<WantRule> = wants
        .iter()
        .filter(|w| matches!(w.name, RULE_TCP | RULE_UDP))
        .cloned()
        .collect();
    let blocks_all = !ok
        && (refused
            || blocking
                .iter()
                .any(|b| blocks_us(b, &stream) == Blocking::Yes));
    let missing: Vec<PortRule> = fix.iter().flat_map(|w| w.ports.iter().copied()).collect();
    let mut said: Vec<String> = vec![];
    let settings_in_the_way = !block_all.is_empty() || !policy.is_empty();
    if ok && settings_in_the_way {
        // Below: which network, and what to do. Not "open" next to that
    } else if ok && !engine_port_known && wants.iter().any(|w| w.name == RULE_TCP) {
        said.push(
            "The link port is open to the local network. Stream ports are checked once Pyrovision \
             Engine answers."
                .into(),
        );
    } else if ok && wants.iter().any(|w| w.name == RULE_TCP) {
        said.push("Stream and link ports are open to the local network.".into());
    } else if ok {
        said.push(
            "The link port is open to the local network. Stream ports are checked once \
             Pyrovision Engine is installed."
                .into(),
        );
    }
    if refused && !block_all.is_empty() {
        said.push(
            "Windows is blocking all incoming connections on this network. Turn that off in \
             Windows Security › Firewall & network protection."
                .into(),
        );
    } else if !block_all.is_empty() {
        said.push(format!(
            "Windows is blocking all incoming connections {some_networks}, and devices there \
             can't connect. Turn that off in Windows Security › Firewall & network protection."
        ));
    }
    if refused && !policy.is_empty() {
        said.push(
            "A policy on this PC ignores local firewall rules. Ask whoever manages it to allow \
             Pyrovision's ports."
                .into(),
        );
    } else if !policy.is_empty() {
        said.push(format!(
            "A policy ignores local firewall rules {some_networks}, and devices there can't \
             connect. Ask whoever manages this PC to allow Pyrovision's ports."
        ));
    }
    if !fix.is_empty() {
        said.push("The Pyrovision firewall rules are missing or out of date.".into());
    }
    // One rule or several (whole sentences for each, no pieces)
    let one = |names: &[&str]| !quoted(names).contains(", ");
    if !windows_blocks.is_empty() {
        let names = quoted(&windows_blocks);
        said.push(if one(&windows_blocks) {
            format!(
                "Windows blocks Pyrovision on this network with rule {names}, made when its \
                 firewall prompt was cancelled. The fix removes it."
            )
        } else {
            format!(
                "Windows blocks Pyrovision on this network with rules {names}, made when \
                 its firewall prompt was cancelled. The fix removes them."
            )
        });
    }
    if !user_blocks.is_empty() {
        let names = quoted(&user_blocks);
        said.push(if one(&user_blocks) {
            format!(
                "Rule {names} blocks Pyrovision on this network. Remove or change it in \
                 Windows Defender Firewall."
            )
        } else {
            format!(
                "Rules {names} block Pyrovision on this network. Remove or change them in \
                 Windows Defender Firewall."
            )
        });
    }
    if !stale.is_empty() {
        said.push(if one(&stale) {
            format!(
                "Rule {} is from an older version. The fix removes it.",
                quoted(&stale)
            )
        } else {
            format!(
                "Rules {} are from an older version. The fix removes them.",
                quoted(&stale)
            )
        });
    }
    if !partial.is_empty() {
        let names = quoted(&partial);
        said.push(if one(&partial) {
            format!(
                "Rule {names} blocks Pyrovision {some_networks}. Remove or change it in Windows \
                 Defender Firewall if devices there can't connect."
            )
        } else {
            format!(
                "Rules {names} block Pyrovision {some_networks}. Remove or change them in \
                 Windows Defender Firewall if devices there can't connect."
            )
        });
    }
    if !no_search.is_empty() {
        let names = quoted(&no_search);
        said.push(if one(&no_search) {
            format!(
                "Rule {names} stops devices finding this PC by themselves. They can still connect \
                 by address."
            )
        } else {
            format!(
                "Rules {names} stop devices finding this PC by themselves. They can still connect \
                 by address."
            )
        });
    }
    if !maybe.is_empty() {
        let names = quoted(&maybe);
        said.push(if one(&maybe) {
            format!(
                "Rule {names} may block Pyrovision on this network, for some addresses, \
                 interfaces or services. Check it in Windows Defender Firewall."
            )
        } else {
            format!(
                "Rules {names} may block Pyrovision on this network, for some addresses, \
                 interfaces or services. Check them in Windows Defender Firewall."
            )
        });
    }
    if !prompt_allows.is_empty() {
        said.push(
            "Windows added a broad rule for Pyrovision; the fix replaces it with ours.".to_string(),
        );
    }
    let detail = said.join(" ");
    // Only the user's own blocking rules or setting: nothing the fix may do
    let fixable = !fix.is_empty() || query_user_blocks || !stale.is_empty();
    let fix_command = (!ok && fixable).then(|| fix_script(&fix, &exes, query_user_blocks, &stale));
    Verdict {
        report: FirewallReport {
            ok,
            detail,
            missing,
            fix_command,
            warning: ok
                && (!maybe.is_empty()
                    || !partial.is_empty()
                    || !no_search.is_empty()
                    || settings_in_the_way),
            blocks_all,
        },
        fix,
        blocks: blocking
            .iter()
            .map(|b| text(b, "name").to_string())
            .collect(),
        query_user_blocks,
        maybe_blocks: maybe
            .iter()
            .chain(partial.iter())
            .chain(no_search.iter())
            .map(|n| n.to_string())
            .collect(),
        stale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::required_ports;
    use serde_json::json;

    const ENGINE: &str = r"C:\Program Files\Pyrovision\Engine\sunshine.exe";
    const HOST: &str = r"C:\Program Files\Pyrovision Host\pyrovision-host.exe";

    fn wants() -> Vec<WantRule> {
        wanted(
            &required_ports(47970),
            Some(ENGINE),
            Some(HOST),
            DEFAULT_BASE_PORT,
        )
    }

    fn rule(name: &str, proto: &str, ports: &str, program: &str, profile: &str) -> Value {
        serde_json::json!({
            "name": name, "enabled": "True", "direction": "Inbound", "action": "Allow",
            "profile": profile, "protocol": proto, "ports": ports, "program": program,
            "remote": "LocalSubnet"
        })
    }

    fn good_rules() -> Vec<Value> {
        vec![
            rule(RULE_TCP, "TCP", "47984,47989,48010", ENGINE, "Any"),
            rule(RULE_UDP, "UDP", "47998-48000", ENGINE, "Any"),
            rule(RULE_LINK, "TCP", "47970", HOST, "Any"),
            rule(RULE_DISCOVERY, "UDP", "5353", HOST, "Any"),
        ]
    }

    fn state(rules: Vec<Value>, profiles_on: bool, networks: &[&str]) -> String {
        let on = if profiles_on { "True" } else { "False" };
        serde_json::json!({
            "rules": rules,
            "profiles": [
                {"name": "Domain", "enabled": on},
                {"name": "Private", "enabled": on},
                {"name": "Public", "enabled": on}
            ],
            "networks": networks,
        })
        .to_string()
    }

    #[test]
    fn the_uninstall_removes_ours_only() {
        let script = remove_script(&[r"C:\Program Files\Pyrovision\pyrovision.exe"]);
        for n in [RULE_TCP, RULE_UDP, RULE_LINK, RULE_DISCOVERY]
            .iter()
            .chain(OLD_RULES.iter())
        {
            assert!(
                script.contains(&format!("-DisplayName '{n}'")),
                "{n}: {script}"
            );
        }
        // Every removal by our names or our programs' prompt rules; nothing else
        for line in script
            .lines()
            .filter(|l| l.contains("Remove-NetFirewallRule"))
        {
            assert!(
                line.contains("-DisplayName 'Pyrovision")
                    || line.starts_with("$ourRules | Where-Object"),
                "{line}"
            );
        }
        assert!(script.contains(query_user_rule_filter()));
        assert!(!remove_script(&[]).contains("$ourRules"));
    }

    #[test]
    fn the_engine_and_the_link_get_their_own_rules() {
        let w = wants();
        assert_eq!(w.len(), 4);
        assert_eq!((w[0].name, w[0].ports.len()), (RULE_TCP, 3));
        assert_eq!(w[0].program.as_deref(), Some(ENGINE));
        assert_eq!((w[1].name, w[1].ports.len()), (RULE_UDP, 1));
        assert_eq!(w[2].name, RULE_LINK);
        assert_eq!(w[2].ports, [PortRule::tcp(47970)]);
        assert_eq!(w[2].program.as_deref(), Some(HOST));
        assert_eq!(
            (w[3].name, w[3].ports[0]),
            (RULE_DISCOVERY, PortRule::udp(5353, 5353))
        );
        assert_eq!(w[3].program.as_deref(), Some(HOST));
        // Only the link asked for: its rule and discovery beside it
        let only = wanted(
            &[PortRule::tcp(47970)],
            Some(ENGINE),
            Some(HOST),
            DEFAULT_BASE_PORT,
        );
        assert_eq!(only.len(), 2);
        assert_eq!(only[0].name, RULE_LINK);
    }

    #[test]
    fn the_fix_opens_every_profile_and_can_run_again() {
        let s = fix_script(&wants(), &[HOST], false, &[]);
        assert_eq!(s.matches("New-NetFirewallRule").count(), 4);
        assert_eq!(s.matches("-Profile Any").count(), 4);
        // Nothing here changes a network's category or a rule that isn't ours
        for never in [
            "NetConnectionProfile",
            "Set-NetFirewallRule",
            "NetworkCategory",
        ] {
            assert!(!s.contains(never), "{s}");
        }
        assert!(s.contains("-RemoteAddress LocalSubnet"));
        // Each rule replaces any older one of its name (netsh's or an earlier fix's)
        for n in [RULE_TCP, RULE_UDP, RULE_LINK, RULE_DISCOVERY] {
            let remove = s
                .find(&format!("Remove-NetFirewallRule -DisplayName '{n}'"))
                .unwrap();
            let add = s
                .find(&format!("New-NetFirewallRule -DisplayName '{n}'"))
                .unwrap();
            assert!(remove < add);
        }
        assert!(s.contains(&format!(
            "-Protocol TCP -LocalPort '47984','47989','48010' -RemoteAddress LocalSubnet -Profile Any -Program '{ENGINE}'"
        )));
        assert!(s.contains("-Protocol UDP -LocalPort '47998-48000'"));
        assert!(s.contains(&format!(
            "-Protocol UDP -LocalPort '5353' -RemoteAddress LocalSubnet -Profile Any -Program '{HOST}'"
        )));
        assert!(s.contains(&format!(
            "-Protocol TCP -LocalPort '47970' -RemoteAddress LocalSubnet -Profile Any -Program '{HOST}'"
        )));
        // Every rule in the local store, read and written
        assert_eq!(s.matches(" -PolicyStore PersistentStore").count(), 8, "{s}");
        // A quote in a path stays inside its string
        let odd = wanted(
            &[PortRule::tcp(47970)],
            None,
            Some(r"C:\Jo's\pyrovision-host.exe"),
            DEFAULT_BASE_PORT,
        );
        assert!(
            fix_script(&odd, &[], false, &[]).contains(r"-Program 'C:\Jo''s\pyrovision-host.exe'")
        );
    }

    /// No engine installed: no rule for its ports at all (it would be for any program); the
    /// Host's own rules only, and the check doesn't ask for the stream ports.
    #[test]
    fn without_an_engine_only_the_hosts_rules_are_made() {
        let w = wanted(&required_ports(47970), None, Some(HOST), DEFAULT_BASE_PORT);
        let names: Vec<&str> = w.iter().map(|w| w.name).collect();
        assert_eq!(names, [RULE_LINK, RULE_DISCOVERY]);
        let s = fix_script(&w, &[HOST], false, &[]);
        assert_eq!(s.matches("New-NetFirewallRule").count(), 2);
        assert!(!s.contains(RULE_TCP) && !s.contains(RULE_UDP), "{s}");
        // Nothing installed: the link's rule is missing, the stream ports aren't listed
        let v = evaluate(&w, &state(vec![], true, &[]));
        assert_eq!(
            v.report.missing,
            [PortRule::tcp(47970), PortRule::udp(5353, 5353)]
        );
        // With it: OK, and it says the stream ports wait for the engine
        let v = evaluate(&w, &state(good_rules().split_off(2), true, &[]));
        assert!(v.report.ok, "{v:?}");
        assert!(
            v.report
                .detail
                .contains("once Pyrovision Engine is installed"),
            "{}",
            v.report.detail
        );
        // No rule is ever for any program
        for w in wanted(
            &required_ports(47970),
            Some(ENGINE),
            Some(HOST),
            DEFAULT_BASE_PORT,
        ) {
            assert!(w.program.is_some(), "{w:?}");
        }
    }

    /// The check's verdict on `state` with the engine and the Host where they are.
    fn eval(state: &str) -> Verdict {
        evaluate(&wants(), state)
    }

    #[test]
    fn the_new_rules_pass_the_check() {
        let v = eval(&state(good_rules(), true, &["Private"]));
        assert!(v.report.ok, "{v:?}");
        assert!(!v.report.warning);
        assert!(v.report.missing.is_empty() && v.report.fix_command.is_none());
        // Ports in another order, a program path in another case: the same rules
        let mut r = good_rules();
        r[0] = rule(
            RULE_TCP,
            "TCP",
            "48010,47984,47989",
            &ENGINE.to_uppercase(),
            "Domain, Private, Public",
        );
        assert!(eval(&state(r, true, &[])).report.ok);
    }

    /// An older engine installer's rules (patch 0050): any port, Private or Domain only.
    fn old_rules() -> Vec<Value> {
        vec![
            rule(OLD_RULES[3], "Any", "Any", ENGINE, "Private"),
            rule(OLD_RULES[4], "Any", "Any", ENGINE, "Domain"),
        ]
    }

    #[test]
    fn rules_of_older_versions_go_and_ours_take_over() {
        let v = eval(&state(old_rules(), true, &[]));
        assert!(!v.report.ok);
        assert_eq!(v.stale, OLD_RULES[3..5]);
        assert_eq!(v.fix.len(), 4, "they don't stand in for ours");
        assert!(
            v.report.detail.contains("are from an older version"),
            "{}",
            v.report.detail
        );
        let cmd = v.report.fix_command.unwrap();
        let gone = cmd
            .find("Remove-NetFirewallRule -DisplayName 'Pyrovision Engine (Private)'")
            .unwrap();
        assert!(
            gone > cmd.rfind("New-NetFirewallRule").unwrap(),
            "new rules first: {cmd}"
        );
        // Ours in place, one old one left, even with no engine: only that goes
        let mut r = good_rules();
        r.push(rule(
            "Pyrovision TCP",
            "TCP",
            "47984",
            "Any",
            "Domain, Private",
        ));
        let v = eval(&state(r.clone(), true, &[]));
        assert!(!v.report.ok && v.fix.is_empty());
        assert_eq!(v.stale, ["Pyrovision TCP"]);
        assert!(v.report.detail.contains("is from an older version"));
        let no_engine = wanted(&required_ports(47970), None, Some(HOST), DEFAULT_BASE_PORT);
        assert_eq!(
            evaluate(&no_engine, &state(r, true, &[])).stale,
            ["Pyrovision TCP"]
        );
    }

    /// The engine's ports follow its config's `port`; the link's doesn't.
    #[test]
    fn a_moved_engine_port_moves_the_rules() {
        let w = wanted(&required_ports(47970), Some(ENGINE), Some(HOST), 48989);
        assert_eq!(
            w[0].ports,
            [
                PortRule::tcp(48984),
                PortRule::tcp(48989),
                PortRule::tcp(49010)
            ]
        );
        assert_eq!(w[1].ports, [PortRule::udp(48998, 49000)]);
        assert_eq!(w[2].ports, [PortRule::tcp(47970)]);
        assert_eq!(w[3].ports, [PortRule::udp(5353, 5353)]);
        // Rules for the default ports no longer do
        let v = evaluate(&w, &state(good_rules(), true, &[]));
        let names: Vec<&str> = v.fix.iter().map(|w| w.name).collect();
        assert_eq!(names, [RULE_TCP, RULE_UDP]);
    }

    /// The engine's highest valid base port: no offset leaves the valid ports.
    #[test]
    fn the_engines_highest_port_stays_in_range() {
        let w = wanted(&required_ports(47970), Some(ENGINE), Some(HOST), 65514);
        assert_eq!(w[1].ports, [PortRule::udp(65523, 65525)]);
        assert_eq!(w[0].ports[2], PortRule::tcp(65535));
    }

    /// The engine not answering: rules for a port it moved to stay, nothing is called open, and
    /// only a rule that's absent is made.
    #[test]
    fn an_unknown_engine_port_replaces_no_stream_rule() {
        let mut r = good_rules();
        r[0] = rule(RULE_TCP, "TCP", "48984,48989,49010", ENGINE, "Any");
        r[1] = rule(RULE_UDP, "UDP", "48998-49000", ENGINE, "Any");
        let s = state(r, true, &["Public"]);
        let v = evaluate_port_unknown(&wants(), &s);
        assert!(v.report.ok && !v.report.warning, "{v:?}");
        assert!(v.report.fix_command.is_none());
        assert!(
            v.report.detail.contains("once Pyrovision Engine answers"),
            "{}",
            v.report.detail
        );
        assert!(!v.report.detail.contains("Stream and link ports are open"));
        // Known, the same rules are wrong
        assert_eq!(eval(&s).fix.len(), 2);
        // Absent or short of a profile: still made
        let mut r = good_rules();
        r.remove(0);
        r[0]["profile"] = "Private".into();
        let names: Vec<String> = evaluate_port_unknown(&wants(), &state(r, true, &[]))
            .fix
            .iter()
            .map(|w| w.name.to_string())
            .collect();
        assert_eq!(names, [RULE_TCP, RULE_UDP]);
        // The link's and discovery's ports are ours to know
        let mut r = good_rules();
        r[2]["ports"] = "1".into();
        let v = evaluate_port_unknown(&wants(), &state(r, true, &[]));
        assert_eq!(v.fix.len(), 1);
    }

    /// The firewall off on the LAN's profile, on for a virtual adapter's: nothing fails, because
    /// nothing is stopping devices on the LAN.
    #[test]
    fn a_network_with_the_firewall_off_stops_a_failure() {
        let mut s: Value =
            serde_json::from_str(&state(good_rules(), true, &["Private", "Public"])).unwrap();
        s["profiles"][1]["enabled"] = "False".into();
        s["profiles"][2]["allow_inbound"] = "False".into();
        let v = eval(&s.to_string());
        assert!(v.report.ok && v.report.warning, "{v:?}");
        let mut b = block("Mine", "TCP", "Any", HOST, false);
        b["profile"] = "Public".into();
        s["profiles"][2]["allow_inbound"] = "True".into();
        s["blocks"] = json!([b]);
        let v = eval(&s.to_string());
        assert!(v.report.ok && v.report.warning, "{v:?}");
    }

    /// The VM's state (report 2026-11-05-0015): release 21's rules, the network on Public, and
    /// the two Block rules a cancelled prompt left there. One fix removes those two and the old
    /// rules, and makes ours; Health then says all is well with nothing else to do.
    #[test]
    fn the_cancelled_prompt_on_a_public_network_is_fixed() {
        let lower = HOST.to_lowercase();
        let blocked = |proto: &str| {
            json!({
                "name": "Pyrovision Host", "profile": "Public", "program": lower, "windows": true,
                "store": format!("v2.10|Action=Block|Active=TRUE|Dir=In|Protocol={proto}|Profile=Public|App={lower}|Name=Pyrovision Host|"),
            })
        };
        let old = vec![
            rule(OLD_RULES[3], "Any", "Any", ENGINE, "Private"),
            rule(OLD_RULES[4], "Any", "Any", ENGINE, "Domain"),
            rule(RULE_LINK, "TCP", "47970", HOST, "Domain, Private"),
        ];
        let mut s: Value = serde_json::from_str(&state(old, true, &["Public"])).unwrap();
        s["blocks"] = json!([blocked("6"), blocked("17")]);
        let v = eval(&s.to_string());
        assert!(!v.report.ok && !v.report.warning, "{v:?}");
        assert!(v.query_user_blocks);
        assert_eq!(v.fix.len(), 4);
        let cmd = v.report.fix_command.unwrap();
        // The rules first, then the Block rules, then the old ones
        let made = cmd.rfind("New-NetFirewallRule").unwrap();
        let unblocked = cmd.find("$ourRules | Where-Object").unwrap();
        let old_gone = cmd
            .find("Remove-NetFirewallRule -DisplayName 'Pyrovision Engine (Private)'")
            .unwrap();
        assert!(made < unblocked && unblocked < old_gone, "{cmd}");
        // After it
        let v = eval(&state(good_rules(), true, &["Public"]));
        assert!(v.report.ok && !v.report.warning, "{v:?}");
    }

    /// The installer makes the rules with this same code (`custom_actions.wxs`: the MSI runs
    /// `pyrovision.exe --admin firewall` and, at a full uninstall, `--admin firewall-remove`),
    /// at the defaults the verb and the check share, and no longer has rules of its own.
    #[test]
    fn the_installer_makes_the_rules_with_this_code() {
        let wxs = super::super::engine_installer_file("packaging/windows/wix/custom_actions.wxs");
        assert!(wxs.contains(
            "    <CustomAction Id=\"SetPvFirewall\" Property=\"PvFirewall\" Value=\"&quot;[INSTALL_ROOT]pyrovision.exe&quot; --admin firewall\"/>"
        ));
        assert!(wxs.contains("&quot;[INSTALL_ROOT]pyrovision.exe&quot; --admin firewall-remove"));
        // No WiX rules beside them
        for name in [RULE_TCP, RULE_UDP] {
            assert!(!wxs.contains(&format!("Name=\"{name}\"")), "{name}");
        }
        assert!(!wxs.contains("FirewallException"));
        // The installer's defaults are the check's
        assert_eq!(super::super::admin::DEFAULT_ENGINE_PORT, DEFAULT_BASE_PORT);
        assert!(wanted(
            &super::super::required_ports(super::super::admin::DEFAULT_LINK_PORT),
            Some("e"),
            Some("h"),
            DEFAULT_BASE_PORT
        )
        .iter()
        .any(|w| w.name == RULE_LINK
            && w.ports == [PortRule::tcp(super::super::admin::DEFAULT_LINK_PORT)]));
    }

    #[test]
    fn rules_short_of_a_profile_or_for_any_program_are_replaced() {
        // The old fix: every profile, any program
        let mut r = good_rules();
        r[0] = rule(RULE_TCP, "TCP", "47984,47989,48010,47970", "Any", "Any");
        r.remove(2);
        let v = eval(&state(r, true, &["Private"]));
        assert!(!v.report.ok);
        let names: Vec<&str> = v.fix.iter().map(|w| w.name).collect();
        assert_eq!(names, [RULE_TCP, RULE_LINK]);
        assert!(v.report.missing.contains(&PortRule::tcp(47970)));
        assert!(v.report.missing.contains(&PortRule::tcp(47984)));
        assert!(!v.report.missing.iter().any(|p| p.proto == Proto::Udp));
        // The command shown is the script the fix runs
        assert_eq!(
            v.report.fix_command.as_deref(),
            Some(fix_script(&v.fix, &[ENGINE, HOST], false, &[]).as_str())
        );
        // Older rules of ours, Private and Domain only, or one more of a name short of Public
        for profile in ["Domain, Private", "Private", "Public", ""] {
            let mut r = good_rules();
            r[1]["profile"] = profile.into();
            assert_eq!(eval(&state(r, true, &[])).fix.len(), 1, "{profile:?}");
        }
        let mut r = good_rules();
        r.push(rule(RULE_LINK, "TCP", "47970", HOST, "Private"));
        assert_eq!(eval(&state(r, true, &[])).fix[0].name, RULE_LINK);
        // Disabled, or a blocking rule
        let mut r = good_rules();
        r[2]["enabled"] = "False".into();
        assert!(!eval(&state(r, true, &[])).report.ok);
        let mut r = good_rules();
        r[2]["action"] = "Block".into();
        assert!(!eval(&state(r, true, &[])).report.ok);
    }

    /// Another program's or the user's allow rules, on Public or anywhere, are theirs: the
    /// check doesn't look at them and the fix doesn't touch them.
    #[test]
    fn allow_rules_that_arent_ours_are_left_alone() {
        let check = check_script(&[HOST]);
        let fix = fix_script(&wants(), &[HOST], true, &[]);
        for s in [&check, &fix] {
            assert!(!s.contains("Set-NetFirewallRule"), "{s}");
        }
        assert!(!fix.contains("'Allow' -and"), "{fix}");
    }

    /// A blocking rule as the check script lists it.
    fn block(name: &str, proto: &str, ports: &str, program: &str, windows: bool) -> Value {
        serde_json::json!({
            "name": name, "profile": "Private", "protocol": proto, "ports": ports,
            "program": program, "windows": windows
        })
    }

    fn with_blocks(blocks: Vec<Value>) -> String {
        let mut s: Value = serde_json::from_str(&state(good_rules(), true, &["Private"])).unwrap();
        s["blocks"] = serde_json::json!(blocks);
        s.to_string()
    }

    /// Cancel on Windows' firewall prompt (VM report 2026-11-03-0007, finding 1): two blocking
    /// rules for the Host beat our allowing ones. Failing, named, and the fix removes them
    /// (only them).
    #[test]
    fn windows_own_blocking_rules_fail_and_the_fix_removes_them() {
        let v = eval(&with_blocks(vec![
            block("pyrovision-host.exe", "TCP", "Any", HOST, true),
            block("pyrovision-host.exe", "UDP", "Any", HOST, true),
        ]));
        assert!(!v.report.ok && !v.report.warning, "{v:?}");
        assert!(v.query_user_blocks);
        assert!(v.fix.is_empty(), "our rules are fine");
        assert_eq!(
            v.report.detail,
            "Windows blocks Pyrovision on this network with rule \
             \u{201c}pyrovision-host.exe\u{201d}, made when its firewall prompt was cancelled. \
             The fix removes it."
        );
        let cmd = v.report.fix_command.unwrap();
        assert_eq!(
            cmd,
            format!(
                "$ourExes = @('{ENGINE}','{HOST}')
$legacyExes = '{LEGACY_PROGRAMS}'
$store = Get-Item -LiteralPath '{STORE_KEY}' -ErrorAction SilentlyContinue
$apps = @{{}}; foreach ($f in @(Get-NetFirewallApplicationFilter -All -PolicyStore PersistentStore -ErrorAction SilentlyContinue)) {{ $apps[[string]$f.InstanceID] = $f }}
{PROGRAM_FN}
$ourRules = @(Get-NetFirewallRule -PolicyStore PersistentStore -ErrorAction SilentlyContinue | Where-Object {{ {OUR_RULE_FILTER} }})
$ourRules | Where-Object {{ {} }} | Remove-NetFirewallRule",
                query_user_rule_filter()
            )
        );
    }

    /// The prompt's Allow rules for our programs (VM 0019: "Pyrovision Host", Public, any port
    /// and address) aren't OK: Health says so, and the fix removes them with every prompt rule.
    #[test]
    fn windows_prompt_allow_rules_are_replaced() {
        let mut s: Value = serde_json::from_str(&state(good_rules(), true, &["Public"])).unwrap();
        s["prompt_allows"] = json!(["Pyrovision Host", "Pyrovision Host"]);
        let v = eval(&s.to_string());
        assert!(!v.report.ok, "{v:?}");
        assert!(
            v.report.detail.contains(
                "Windows added a broad rule for Pyrovision; the fix replaces it with ours."
            ),
            "{}",
            v.report.detail
        );
        let cmd = v.report.fix_command.unwrap();
        assert!(cmd.contains(query_user_rule_filter()), "{cmd}");
        assert!(!cmd.contains("New-NetFirewallRule"), "{cmd}");
        // The check asks for the enabled ones only (a disabled one opens nothing)
        assert!(query_user_allow_filter().starts_with("[string]$_.Enabled -eq 'True'"));
        let check = check_script(&[HOST]);
        assert!(
            check.contains(&query_user_allow_filter())
                && check.contains("prompt_allows = $promptAllows")
        );
    }

    /// Windows' prompt rule on the LAN's profile, beside a Public virtual adapter: still failing
    /// and still removed. It has no conditions, so "may block" would be wrong.
    #[test]
    fn windows_own_rules_go_on_a_pc_with_two_kinds_of_network() {
        let mut s: Value = serde_json::from_str(&with_blocks(vec![block(
            "pyrovision-host.exe",
            "TCP",
            "Any",
            HOST,
            true,
        )]))
        .unwrap();
        s["networks"] = json!(["Private", "Public"]);
        let v = eval(&s.to_string());
        assert!(!v.report.ok && v.query_user_blocks, "{v:?}");
        assert!(v.report.fix_command.unwrap().contains("Query User"));
        // The user's own: named for what it is, not as a conditional rule
        let mut s: Value =
            serde_json::from_str(&with_blocks(vec![block("Mine", "TCP", "Any", HOST, false)]))
                .unwrap();
        s["networks"] = json!(["Private", "Public"]);
        let v = eval(&s.to_string());
        assert!(v.report.ok && v.report.warning, "{v:?}");
        assert!(v.report.detail.contains("on one of this PC's networks"));
        assert!(!v.report.detail.contains("some addresses"));
    }

    /// A hardening rule against mDNS only: devices can't find the PC by themselves, but can
    /// still reach it by address, so a warning, not a failure with nothing to fix.
    #[test]
    fn a_block_on_mdns_alone_is_a_warning() {
        for b in [
            block("No mDNS", "UDP", "5353", "Any", false),
            block("Range", "UDP", "5000-6000", "Any", false),
        ] {
            let v = eval(&with_blocks(vec![b]));
            assert!(v.report.ok && v.report.warning, "{v:?}");
            assert!(
                v.report.detail.contains("finding this PC"),
                "{}",
                v.report.detail
            );
            assert!(v.blocks.is_empty() && v.report.fix_command.is_none());
        }
        // Also on a stream port: a failure
        let v = eval(&with_blocks(vec![block(
            "Wide",
            "UDP",
            "5000-48000",
            "Any",
            false,
        )]));
        assert!(!v.report.ok, "{v:?}");
        // For the Host's own program, on that port alone: the same. On any port: a block
        let v = eval(&with_blocks(vec![block(
            "Mine", "UDP", "5353", HOST, false,
        )]));
        assert!(v.report.ok && v.report.warning, "{v:?}");
        assert!(
            !eval(&with_blocks(vec![block("Mine", "UDP", "Any", HOST, false)]))
                .report
                .ok
        );
        // TCP on that port isn't in the way
        assert!(
            eval(&with_blocks(vec![block("T", "TCP", "5353", "Any", false)]))
                .report
                .ok
        );
    }

    /// The engine counts as much as the Host: a cancelled prompt for it, or the user's block
    /// on a stream port, keeps devices out too.
    #[test]
    fn blocking_rules_for_the_engine_or_its_ports_count() {
        let v = eval(&with_blocks(vec![block(
            "sunshine.exe",
            "TCP",
            "Any",
            ENGINE,
            true,
        )]));
        assert!(!v.report.ok && v.query_user_blocks, "{v:?}");
        assert!(v.report.missing.is_empty() && v.report.blocks_all, "{v:?}");
        let v = eval(&with_blocks(vec![block(
            "Mine", "TCP", "47984", "Any", false,
        )]));
        assert!(!v.report.ok && !v.query_user_blocks, "{v:?}");
        assert!(v.report.blocks_all, "{v:?}");
        let v = eval(&with_blocks(vec![block("Mine", "UDP", "47999", "", false)]));
        assert!(!v.report.ok && v.report.blocks_all, "{v:?}");
        // The Host's program or the link port alone: devices paired with a code still stream
        for b in [
            block("pyrovision-host.exe", "TCP", "Any", HOST, true),
            block("Mine", "TCP", "47970", "Any", false),
        ] {
            let v = eval(&with_blocks(vec![b]));
            assert!(!v.report.ok && !v.report.blocks_all, "{v:?}");
        }
        // TCP on a UDP-only stream port: not in the way
        let v = eval(&with_blocks(vec![block(
            "Mine", "TCP", "47999", "Any", false,
        )]));
        assert!(v.report.ok, "{v:?}");
    }

    /// The check and the fix pick our programs' rules the same way, comparing the program as
    /// text, never through `-Program`'s wildcards (a path with `[` or `]`).
    #[test]
    fn the_check_and_the_fix_pick_our_rules_alike() {
        let odd = r"C:\Games [x]\Pyrovision Host\pyrovision-host.exe";
        let check = check_script(&[odd]);
        let fix = fix_script(&[], &[odd], true, &[]);
        let picked = format!("Where-Object {{ {OUR_RULE_FILTER} }}");
        assert!(check.contains(&picked), "{check}");
        assert!(fix.contains(&picked), "{fix}");
        for s in [&check, &fix] {
            assert!(s.contains(r"$ourExes = @('C:\Games [x]\Pyrovision Host\pyrovision-host.exe')"));
            assert!(!s.contains("-Program") && !s.contains("-like"), "{s}");
        }
        // The rules are read once, before anything changes
        assert_eq!(fix.matches("$ourRules = ").count(), 1);
        assert!(
            fix.find("$ourRules = ").expect("read")
                < fix.find("Remove-NetFirewallRule").expect("removed"),
            "{fix}"
        );
    }

    /// A blocking rule the user made, for the Host or for any program on the link port, is
    /// named and left alone: Failing, with no fix that would touch it.
    #[test]
    fn the_users_own_blocking_rules_are_named_and_kept() {
        for b in [
            block("My block", "TCP", "Any", &HOST.to_uppercase(), false),
            block("LAN lockdown", "Any", "Any", "Any", false),
            block("Ports", "TCP", "47000-48000", "", false),
            block("Ports", "TCP", "80, 47970", "Any", false),
        ] {
            let name = b["name"].as_str().unwrap().to_string();
            let v = eval(&with_blocks(vec![b]));
            assert!(!v.report.ok, "{name}");
            assert!(!v.query_user_blocks);
            assert_eq!(v.blocks, std::slice::from_ref(&name));
            assert_eq!(
                v.report.detail,
                format!(
                    "Rule \u{201c}{name}\u{201d} blocks Pyrovision on this network. \
                     Remove or change it in Windows Defender Firewall."
                )
            );
            assert!(v.report.fix_command.is_none(), "nothing to fix: {name}");
        }
        // Both kinds: the fix removes Windows' rules only, and both are named
        let v = eval(&with_blocks(vec![
            block("pyrovision-host.exe", "TCP", "Any", HOST, true),
            block("Mine", "TCP", "Any", HOST, false),
            block("Mine 2", "UDP", "Any", HOST, false),
        ]));
        assert!(v.report.detail.contains("The fix removes it."));
        assert!(v
            .report
            .detail
            .contains("Rules \u{201c}Mine\u{201d}, \u{201c}Mine 2\u{201d} block Pyrovision"));
        let cmd = v.report.fix_command.unwrap();
        assert!(cmd.contains("Query User"));
        assert!(!cmd.contains("Mine"), "{cmd}");
        // Not the Host's: another program's, or another port, UDP only on the link port
        let v = eval(&with_blocks(vec![
            block("Other app", "TCP", "Any", r"C:\Other\app.exe", false),
            block("Web", "TCP", "80,443", "Any", false),
            block("Range", "TCP", "1000-2000", "Any", false),
            block("UDP", "UDP", "47970", "Any", false),
        ]));
        assert!(v.report.ok, "{v:?}");
        assert!(v.blocks.is_empty());
    }

    /// A blocking rule only counts on a profile this PC's networks use, and only fails when it
    /// covers them all: a Public virtual adapter beside a Private LAN isn't where devices are.
    /// Windows reports a domain network as "DomainAuthenticated".
    #[test]
    fn blocking_rules_count_on_the_networks_in_use() {
        let on = |profile: &str, networks: &[&str]| {
            let mut b = block("Mine", "TCP", "Any", HOST, false);
            b["profile"] = profile.into();
            let mut s: Value = serde_json::from_str(&with_blocks(vec![b])).unwrap();
            s["networks"] = json!(networks);
            let v = eval(&s.to_string());
            (v.blocks.len(), v.maybe_blocks.len())
        };
        assert_eq!(on("Public", &["Public"]), (1, 0));
        assert_eq!(on("Public", &["Private"]), (0, 0));
        assert_eq!(on("Domain", &["DomainAuthenticated"]), (1, 0));
        assert_eq!(on("Domain, Private", &["Private"]), (1, 0));
        assert_eq!(on("Any", &["Public"]), (1, 0));
        assert_eq!(on("Public", &["Private", "Public"]), (0, 1));
        assert_eq!(on("Any", &["Private", "Public"]), (1, 0));
    }

    /// The filters for blocking rules are one string each in the check and the fix: only
    /// enabled inbound blocking rules; the fix's also needs the "Query User" id Windows'
    /// prompt gives its rules.
    #[test]
    fn the_blocking_rule_filters_are_shared_and_narrow() {
        let b = block_filter();
        for part in [
            "[string]$_.Enabled -eq 'True'",
            "[string]$_.Direction -eq 'Inbound'",
            "[string]$_.Action -eq 'Block'",
        ] {
            assert!(b.contains(part), "{part} not in {b}");
        }
        let qu = query_user_block_filter();
        assert!(qu.starts_with(b));
        assert!(qu.ends_with(" -and [string]$_.Name -match '^(TCP|UDP) Query User\\{'"));
        let check = check_script(&[HOST]);
        assert!(check.contains(&format!("Where-Object {{ {b} }}")));
        assert!(check.contains(&format!("Where-Object {{ {qu} }}")));
        // The check marks a rule as Windows' by the same filter the fix removes with, among
        // the rules of our programs
        assert!(check.contains(&format!(
            "$ourRules = @(if ($ourExes.Count) {{ $all | Where-Object {{ {OUR_RULE_FILTER} }} }})"
        )));
        assert!(check.contains(&format!(
            "$queryUser = @($ourRules | Where-Object {{ {qu} }}"
        )));
        assert!(check.contains("windows = ($queryUser -contains [string]$r.Name)"));
        // The fix removes every prompt rule of our programs, Allow or Block (VM 0019), and only
        // those: the same name test the check's filter uses
        let fix = fix_script(&[], &[HOST], true, &[]);
        let any = query_user_rule_filter();
        assert!(fix.contains(&format!(
            "Where-Object {{ {any} }} | Remove-NetFirewallRule"
        )));
        assert!(qu.ends_with(any));
        // Without our programs' paths nothing is removed
        assert_eq!(fix_script(&[], &[], true, &[]), "");
    }

    /// A blocking rule with other conditions (remote or local addresses, an interface type,
    /// a service, a package) may not keep devices out: named as a warning, never Failing,
    /// never in the fix. One from the local subnet is as good as from anywhere.
    #[test]
    fn conditional_blocking_rules_are_only_mentioned() {
        for (key, value) in [
            ("remote", "203.0.113.0/24"),
            ("local", "192.0.2.5"),
            ("interface", "Wireless"),
            ("service", "Spooler"),
            ("package", "S-1-15-2-1"),
            ("remote_ports", "5000"),
            ("local_user", "O:LSD:(A;;CC;;;S-1-5-21-1)"),
            ("remote_user", "O:LSD:(A;;CC;;;S-1-5-21-2)"),
            ("remote_machine", "O:LSD:(A;;CC;;;S-1-5-21-3)"),
        ] {
            let mut b = block("Narrow", "TCP", "Any", HOST, false);
            b[key] = value.into();
            let v = eval(&with_blocks(vec![b]));
            assert!(v.report.ok && v.report.warning, "{key}: {v:?}");
            assert!(v.blocks.is_empty());
            assert_eq!(v.maybe_blocks, ["Narrow"]);
            assert!(v.report.fix_command.is_none());
            assert!(
                v.report
                    .detail
                    .contains("Rule \u{201c}Narrow\u{201d} may block Pyrovision on this network"),
                "{}",
                v.report.detail
            );
        }
        // Unset conditions as the check script reads them, and the local subnet: a block
        for (key, value) in [
            ("remote", "Any"),
            ("remote", "LocalSubnet"),
            ("remote", "LocalSubnet4"),
            ("remote", "localsubnet6"),
            ("remote_ports", "Any"),
            ("local_user", "Any"),
            ("local", "Any"),
            ("interface", "Any"),
            ("service", "Any"),
            ("package", ""),
        ] {
            let mut b = block("Wide", "TCP", "Any", HOST, false);
            b[key] = value.into();
            let v = eval(&with_blocks(vec![b]));
            assert!(!v.report.ok, "{key}={value}: {v:?}");
            assert_eq!(v.blocks, ["Wide"]);
        }
        // The check reads each condition
        let s = check_script(&[HOST]);
        for part in [
            "remote = (@($s.RemoteAddress) -join ',')",
            "local = (@($s.LocalAddress) -join ',')",
            "interface = [string]$i.InterfaceType",
            "service = [string]$v.Service",
            "package = [string]$a.Package",
            "remote_ports = (@($p.RemotePort) -join ',')",
            "local_user = [string]$u.LocalUser",
            "remote_user = [string]$u.RemoteUser",
            "remote_machine = [string]$u.RemoteMachine",
        ] {
            assert!(s.contains(part), "{part}");
        }
    }

    #[test]
    fn a_firewall_off_everywhere_blocks_nothing() {
        let v = eval(&state(vec![], false, &["Private"]));
        assert!(v.report.ok && !v.report.warning);
        assert!(v.report.detail.starts_with("Windows Firewall is off"));
        // On (or unknown): the rules are needed
        assert!(!eval(&state(vec![], true, &[])).report.ok);
        // Off on the network this PC is on, on elsewhere: nothing blocks it here
        let mut s: Value = serde_json::from_str(&state(vec![], true, &["Public"])).unwrap();
        s["profiles"][2]["enabled"] = "False".into();
        assert!(eval(&s.to_string()).report.ok);
        // Off for two profiles only, with no networks read: still needed
        let mut s: Value = serde_json::from_str(&state(vec![], false, &[])).unwrap();
        s["profiles"][2]["enabled"] = "True".into();
        assert!(!eval(&s.to_string()).report.ok);
    }

    /// The rules work the same on any network, so a public one needs nothing and says
    /// nothing, and the check never suggests changing the network's category.
    #[test]
    fn a_public_network_is_just_another_network() {
        let v = eval(&state(good_rules(), true, &["Public"]));
        assert!(v.report.ok && !v.report.warning, "{v:?}");
        assert!(v.report.fix_command.is_none());
        assert_eq!(
            v.report.detail,
            "Stream and link ports are open to the local network."
        );
        // PowerShell's one-element lists come as the element itself
        let mut s: Value = serde_json::from_str(&state(good_rules(), true, &[])).unwrap();
        s["networks"] = "Public".into();
        s["rules"] = serde_json::json!(null);
        let v = eval(&s.to_string());
        assert!(!v.report.ok && !v.report.warning);
        assert_eq!(v.fix.len(), 4);
        assert!(
            !v.report.detail.to_lowercase().contains("private"),
            "{}",
            v.report.detail
        );
    }

    /// "Block all incoming connections" and a policy that ignores local rules beat every allow
    /// rule. Neither is ours to change: we say so, and only fail when every network here is
    /// affected.
    #[test]
    fn block_all_and_policy_are_named_and_never_changed() {
        let with = |key: &str, networks: &[&str], profile: usize| {
            let mut s: Value = serde_json::from_str(&state(good_rules(), true, networks)).unwrap();
            s["profiles"][profile][key] = "False".into();
            eval(&s.to_string())
        };
        // Index 2 is Public
        for (key, says) in [
            ("allow_inbound", "blocking all incoming connections"),
            ("allow_local", "ignores local firewall rules"),
        ] {
            let v = with(key, &["Public"], 2);
            assert!(!v.report.ok && !v.report.warning, "{v:?}");
            assert!(v.report.blocks_all, "{v:?}");
            assert!(v.report.detail.contains(says), "{}", v.report.detail);
            assert!(v.report.fix_command.is_none());
            // On a profile no network here uses: nothing wrong
            let v = with(key, &["Private"], 2);
            assert!(v.report.ok && !v.report.warning, "{v:?}");
            // On one of two networks: a warning
            let v = with(key, &["Private", "Public"], 2);
            assert!(v.report.ok && v.report.warning, "{v:?}");
            assert!(v.report.detail.contains("one of this PC's networks"));
            assert!(!v.report.detail.contains("are open"), "{}", v.report.detail);
            // No networks read: any profile may be the one in use
            let v = with(key, &[], 2);
            assert!(v.report.ok && v.report.warning, "{v:?}");
            assert!(v.report.detail.contains(says), "{}", v.report.detail);
            assert!(
                v.report.detail.contains("on some networks"),
                "{}",
                v.report.detail
            );
        }
        // Each network refused, by a different setting: nothing gets through
        let mut s: Value =
            serde_json::from_str(&state(good_rules(), true, &["Private", "Public"])).unwrap();
        s["profiles"][1]["allow_inbound"] = "False".into();
        s["profiles"][2]["allow_local"] = "False".into();
        assert!(!eval(&s.to_string()).report.ok);
        // "NotConfigured" isn't "False"
        let mut s: Value = serde_json::from_str(&state(good_rules(), true, &["Public"])).unwrap();
        s["profiles"][2]["allow_inbound"] = "NotConfigured".into();
        assert!(eval(&s.to_string()).report.ok);
    }

    #[test]
    fn the_check_reads_enum_names_not_translated_text() {
        let s = check_script(&[HOST]);
        assert!(s.contains(
            "$all = @(Get-NetFirewallRule -PolicyStore PersistentStore -ErrorVariable rulesErr)"
        ));
        assert_eq!(s.matches("-PolicyStore PersistentStore").count(), 4, "{s}");
        assert!(s.contains("Get-NetFirewallProfile"));
        assert!(s.contains("ConvertTo-Json"));
        assert!(s.contains("'Pyrovision Engine (Private)','Pyrovision Engine (Domain)'"));
        assert!(s.contains("Get-NetFirewallProfile -PolicyStore ActiveStore"));
        // A rule's path may be written with environment variables
        assert!(PROGRAM_FN
            .contains("if ($p -match '%') { $p = [Environment]::ExpandEnvironmentVariables($p) }"));
        assert!(s.contains(PROGRAM_FN));
        assert_eq!(s.matches("program = (Prog $id);").count(), 2, "{s}");
        assert!(s.contains("allow_local = [string]$_.AllowLocalFirewallRules"));
        assert!(s.contains("allow_inbound = [string]$_.AllowInboundRules"));
        assert!(!s.contains("netsh"));
        assert!(s.contains(&format!("$ourExes = @('{HOST}')")));
        assert!(check_script(&[]).contains("$ourExes = @()"));
        // Typographic quotes in a path stay inside the string too
        assert!(check_script(&[r"C:\Jo’s\pyrovision-host.exe"])
            .contains(r"$ourExes = @('C:\Jo’’s\pyrovision-host.exe')"));
    }

    /// The rules and the filters that may be read unelevated are read once for all rules and
    /// joined by `InstanceID`, never looked up per rule, name or program: each lookup goes
    /// through all of the PC's rules (8-11 s with 475, VM report 2026-11-03-0010).
    #[test]
    fn the_check_reads_each_filter_once() {
        let s = check_script(&[HOST]);
        for f in ["Application", "Service", "Security"] {
            let read = format!("ById (Get-NetFirewall{f}Filter -All -PolicyStore PersistentStore");
            assert_eq!(s.matches(&read).count(), 1, "{read}");
        }
        // The last two only blocking rules need: only when there are any
        assert!(s.contains("if ($blockRules.Count) {"));
        assert_eq!(s.matches("Get-NetFirewallRule").count(), 1, "{s}");
        for per_rule in ["-DisplayName", "-Program"] {
            assert!(!s.contains(per_rule), "{per_rule} in {s}");
        }
        assert!(s.contains("$h[[string]$f.InstanceID] = $f"));
        // Our rules by name (any case), each under the name the Host gives it
        assert!(s.contains("$n = @($names -eq [string]$r.DisplayName); if ($n.Count) {"));
        assert!(s.contains("name = $n[0];"));
    }

    /// Windows refusing the rules or their programs unelevated is said as it is, never OK: the
    /// errors are collected (`SilentlyContinue` alone hides "Access denied"), and a rule's
    /// program also comes from the registry's copy, readable unelevated.
    #[test]
    fn a_check_windows_refuses_is_a_warning() {
        let s = check_script(&[HOST]);
        assert!(s.contains("-ErrorVariable rulesErr") && s.contains("-ErrorVariable appsErr"));
        assert!(s.contains(
            "$unread = $(if ($rulesErr.Count) { [string]$rulesErr[0] } elseif ($appsErr.Count -and -not $store) { [string]$appsErr[0] } else { '' })"
        ));
        assert!(s.contains("unread = $unread"));
        // The program falls back to the rule's string in the registry
        assert!(PROGRAM_FN.contains("$store.GetValue($id) -match '\\|App=([^|]*)'"));
        // Both present (an Option's None would compare below any Some), the function first
        let defined = s.find(PROGRAM_FN).expect("Prog is defined");
        let used = s.find("$ourRules = ").expect("$ourRules is read");
        assert!(defined < used, "{s}");
        let fix = fix_script(&[], &[HOST], true, &[]);
        let defined = fix.find(PROGRAM_FN).expect("Prog is defined in the fix");
        let used = fix
            .find("$ourRules = ")
            .expect("$ourRules is read in the fix");
        assert!(defined < used, "{fix}");
        let mut st: Value = serde_json::from_str(&state(good_rules(), true, &["Private"])).unwrap();
        assert!(eval(&st.to_string()).report.ok);
        st["unread"] = "Access is denied.".into();
        let v = eval(&st.to_string());
        assert!(v.report.ok && v.report.warning, "{v:?}");
        assert!(
            v.report
                .detail
                .starts_with("Couldn't read the firewall rules (Windows said: Access is denied.)"),
            "{}",
            v.report.detail
        );
        assert!(!v.report.blocks_all, "{v:?}");
        let cmd = v.report.fix_command.unwrap();
        assert!(cmd.contains("New-NetFirewallRule") && cmd.contains(query_user_rule_filter()));
        // The check itself failed or printed no state
        for state in ["", "null", "[]", "Get-NetFirewallRule: x"] {
            let v = eval(state);
            assert!(
                v.report.ok && v.report.warning && !v.report.blocks_all,
                "{state}: {v:?}"
            );
            assert!(v.report.fix_command.is_some());
        }
        // An empty message is no refusal
        st["unread"] = "".into();
        assert!(eval(&st.to_string()).report.ok);
    }

    /// Windows' prompt rules for our programs before 0.2.0 (the separate Host, the engine in
    /// Pyrovision\Engine) are ours too: their Allow rules outlived the upgrade while Health said
    /// OK (VM report 0019). The pattern is checked here with the same regular expression.
    #[test]
    fn prompt_rules_for_our_older_programs_are_ours() {
        let re = regex::RegexBuilder::new(LEGACY_PROGRAMS)
            .case_insensitive(true)
            .build()
            .unwrap();
        for ours in [
            r"C:\Program Files\Pyrovision Host\pyrovision-host.exe",
            r"c:\program files\pyrovision host\pyrovision-host.exe",
            r"C:\Users\Zoë\AppData\Local\Pyrovision Host\pyrovision-host.exe",
            r"C:\Users\jo\AppData\Local\Pyrovision Host\pyrovision.exe",
            r"C:\Program Files\Pyrovision\Engine\sunshine.exe",
            r"D:\Apps\Pyrovision\Engine\pyrovision-engine.exe",
        ] {
            assert!(re.is_match(ours), "{ours}");
        }
        for theirs in [
            r"C:\Program Files\Sunshine\sunshine.exe",
            r"C:\Program Files\Apollo\sunshine.exe",
            r"C:\Program Files\Pyrovision Host\pyrovision-host.exe.bak",
            r"C:\Program Files\Not Pyrovision Hosts\pyrovision-host.exe",
            r"C:\Tools\pyrovision-host.exe",
            "",
        ] {
            assert!(!re.is_match(theirs), "{theirs}");
        }
        // The check and the fix both use it, the same way
        let check = check_script(&[HOST]);
        let fix = fix_script(&[], &[HOST], true, &[]);
        let remove = remove_script(&[HOST]);
        for s in [&check, &fix, &remove] {
            assert!(
                s.contains(&format!("$legacyExes = '{LEGACY_PROGRAMS}'")),
                "{s}"
            );
            assert!(s.contains(OUR_RULE_FILTER), "{s}");
        }
        assert!(OUR_RULE_FILTER.contains("-match $legacyExes"));
        // Only Windows' prompt rules are removed by program: never a rule the user made
        for s in [&fix, &remove] {
            assert!(s.contains(&format!(
                "$ourRules | Where-Object {{ {} }} | Remove-NetFirewallRule",
                query_user_rule_filter()
            )));
            assert_eq!(s.matches("$ourRules |").count(), 1, "{s}");
        }
    }

    /// Unelevated, where the Host runs, `-All` on these filters is denied and PowerShell's
    /// `SilentlyContinue` hides it, so every rule looked portless and Health always Failing
    /// (VM report 0014). They come from the store, per rule only when it can't be read.
    #[test]
    fn the_check_doesnt_read_what_is_denied_unelevated() {
        let s = check_script(&[HOST]);
        for f in ["Port", "Address", "InterfaceType"] {
            assert!(
                !s.contains(&format!("Get-NetFirewall{f}Filter -All")),
                "{f}"
            );
            assert!(s.contains(&format!("$r | Get-NetFirewall{f}Filter")), "{f}");
        }
        assert!(s.contains(&format!("Get-Item -LiteralPath '{STORE_KEY}'")));
        assert_eq!(s.matches("store = $raw;").count(), 2, "{s}");
        assert_eq!(s.matches("if (-not $raw) {").count(), 2, "{s}");
    }

    fn stored(raw: &str) -> Value {
        let mut rule = json!({ "name": "r", "store": raw });
        from_store(&mut rule);
        rule
    }

    #[test]
    fn a_stored_rule_reads_as_its_filters_do() {
        let r = stored(
            r"v2.33|Action=Allow|Active=TRUE|Dir=In|Protocol=6|Profile=Domain|Profile=Private|LPort=47970|RA4=LocalSubnet|RA6=LocalSubnet|App=C:\Program Files\Pyrovision Host\pyrovision-host.exe|Name=Pyrovision Host link|",
        );
        assert_eq!(text(&r, "protocol"), "TCP");
        assert_eq!(text(&r, "ports"), "47970");
        assert_eq!(text(&r, "remote"), "LocalSubnet");
        assert_eq!(text(&r, "remote_ports"), "Any");
        assert_eq!(text(&r, "local"), "Any");
        assert_eq!(text(&r, "interface"), "Any");

        // Keys repeat per value, and absent means any
        let r = stored("v2.33|Action=Block|Dir=In|Protocol=17|LPort=47998|LPort=48000-48010|RPort=9|LA4=192.0.2.1|LA6=2001:db8::1|IFType=Lan|IFType=Wireless|");
        assert_eq!(text(&r, "protocol"), "UDP");
        assert_eq!(port_set(text(&r, "ports")), ["47998", "48000-48010"]);
        assert!(ports_cover(text(&r, "ports"), 48005));
        assert_eq!(text(&r, "remote_ports"), "9");
        assert_eq!(text(&r, "local"), "192.0.2.1,2001:db8::1");
        assert_eq!(text(&r, "interface"), "Lan,Wireless");
        assert_eq!(text(&r, "remote"), "Any");
        let r = stored("v2.33|Action=Allow|Dir=In|App=x|");
        assert_eq!(text(&r, "protocol"), "Any");
        assert_eq!(text(&r, "ports"), "Any");

        // A range under the later key: the engine's UDP rule
        let r = stored("v2.33|Protocol=17|LPort2_10=47998-48000|LPort=48010|");
        assert_eq!(port_set(text(&r, "ports")), ["47998-48000", "48010"]);
        // Further keyword keys are addresses too
        assert_eq!(
            text(&stored("v2.33|RA43=Ply2Renders|"), "remote"),
            "Ply2Renders"
        );

        // Other protocols stay as they are, so never count as TCP or any
        assert_eq!(text(&stored("v2.33|Protocol=1|"), "protocol"), "1");
        // Named ports and keyword addresses
        let r = stored(
            "v2.33|Protocol=6|LPort=RPC|LPort2_10=IPTLSIn|RPort2_20=CortanaOut|RA42=IntErnet|",
        );
        assert_eq!(text(&r, "ports"), "RPC,IPTLSIn");
        assert_eq!(text(&r, "remote_ports"), "CortanaOut");
        assert_eq!(text(&r, "remote"), "IntErnet");
        assert!(!ports_cover(text(&r, "ports"), 47970));
        // One family's local subnet
        assert_eq!(
            text(&stored("v2.33|RA4=LocalSubnet|"), "remote"),
            "LocalSubnet4"
        );
        assert_eq!(
            text(&stored("v2.33|RA6=LocalSubnet|"), "remote"),
            "LocalSubnet6"
        );
        // No string: the filters read per rule stay
        let mut rule = json!({ "store": null, "ports": "1" });
        from_store(&mut rule);
        assert_eq!(text(&rule, "ports"), "1");
        let mut rule = json!({ "store": "", "ports": "1" });
        from_store(&mut rule);
        assert_eq!(text(&rule, "ports"), "1");
    }

    fn stored_rule(name: &str, proto: &str, ports: &str, program: &str) -> Value {
        json!({
            "name": name, "enabled": "True", "direction": "Inbound", "action": "Allow",
            "profile": "Any", "program": program, "protocol": "", "ports": "", "remote": "",
            "store": format!("v2.33|Action=Allow|Active=TRUE|Dir=In|{proto}{ports}RA4=LocalSubnet|RA6=LocalSubnet|App={program}|Name={name}|"),
        })
    }

    /// Rules written to the grammar (hand-made; real strings are checked on Windows), with
    /// their filters empty as the script sends them when there's a string: the link's and
    /// the engine's pass the check.
    #[test]
    fn stored_rules_pass_the_check() {
        let wants = wants();
        let link_only: Vec<WantRule> = wants
            .iter()
            .filter(|w| w.name == RULE_LINK || w.name == RULE_DISCOVERY)
            .cloned()
            .collect();
        let link = stored_rule(RULE_LINK, "Protocol=6|", "LPort=47970|", HOST);
        let tcp = stored_rule(
            RULE_TCP,
            "Protocol=6|",
            "LPort=47984|LPort=47989|LPort=48010|",
            ENGINE,
        );
        let udp = stored_rule(RULE_UDP, "Protocol=17|", "LPort2_10=47998-48000|", ENGINE);
        let discovery = stored_rule(RULE_DISCOVERY, "Protocol=17|", "LPort=5353|", HOST);
        let rules = vec![link, tcp, udp, discovery];
        let state = json!({ "rules": rules, "profiles": [], "networks": ["Public"] }).to_string();
        let v = evaluate(&wants, &state);
        assert!(v.report.ok, "{v:?}");
        let v = evaluate(&link_only, &state);
        assert!(v.report.ok, "{v:?}");
        // One rule alone, which PowerShell writes as the object rather than a list
        let one = stored_rule(RULE_LINK, "Protocol=6|", "LPort=47970|", HOST);
        let link_alone: Vec<WantRule> = wants
            .iter()
            .filter(|w| w.name == RULE_LINK)
            .cloned()
            .collect();
        let state = json!({ "rules": one, "profiles": [], "networks": [] }).to_string();
        assert!(evaluate(&link_alone, &state).report.ok);
        // A blocking rule's conditions count too
        let block = json!({ "name": "b", "profile": "Private", "program": HOST, "windows": true,
            "store": "v2.33|Action=Block|Dir=In|Protocol=6|App=x|" });
        let state = json!({ "rules": rules, "blocks": [block], "profiles": [], "networks": [] })
            .to_string();
        assert!(!evaluate(&wants, &state).report.ok);
    }
}

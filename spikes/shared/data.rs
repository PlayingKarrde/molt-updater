//! Fake data shared by both spike prototypes (included with `#[path]`), so the
//! Slint and iced prototypes render exactly the same 500 rows and run exactly
//! the same simulated download load.

#![allow(dead_code)]

use std::time::Duration;

pub const APP_COUNT: usize = 500;
pub const CONCURRENT_DOWNLOADS: usize = 20;
/// Progress is pushed at this interval per row (10 Hz), matching PLAN §5.3.
pub const TICK: Duration = Duration::from_millis(100);

pub const CATEGORIES: [&str; 3] = ["Games", "Tools", "Media"];
pub const SMART_VIEWS: [&str; 5] = ["All", "Updates", "Failed", "Not installed", "Skipped"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Portable,
    Installer,
    Package,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Portable => "P",
            Kind::Installer => "I",
            Kind::Package => "K",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Portable => "Portable",
            Kind::Installer => "Installer",
            Kind::Package => "Package",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    UpToDate,
    Update,
    Failed,
    NotInstalled,
    Skipped,
    /// Downloading, 0.0..=1.0
    Downloading(f32),
}

impl Status {
    pub fn label(self) -> String {
        match self {
            Status::UpToDate => "Up to date".into(),
            Status::Update => "Update available".into(),
            Status::Failed => "Failed".into(),
            Status::NotInstalled => "Not installed".into(),
            Status::Skipped => "Skipped".into(),
            Status::Downloading(p) => format!("Downloading {}%", (p * 100.0).round() as i32),
        }
    }
    /// Sort rank for the Status column.
    pub fn rank(self) -> u8 {
        match self {
            Status::Downloading(_) => 0,
            Status::Failed => 1,
            Status::Update => 2,
            Status::NotInstalled => 3,
            Status::Skipped => 4,
            Status::UpToDate => 5,
        }
    }
}

#[derive(Debug, Clone)]
pub struct App {
    pub id: usize,
    pub name: String,
    pub owner: String,
    pub kind: Kind,
    pub category: usize,
    pub current: String,
    pub available: String,
    pub status: Status,
}

/// Tiny deterministic xorshift RNG so both prototypes get identical data
/// without pulling in `rand`.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.max(1))
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
}

const SYL: [&str; 24] = [
    "ka", "ro", "mi", "zen", "lu", "tor", "ax", "vel", "no", "dri", "fy", "sha", "rex", "pod",
    "qua", "bit", "ion", "lyn", "mo", "tek", "sol", "gra", "vox", "ely",
];
const OWNERS: [&str; 16] = [
    "ShareX",
    "obsproject",
    "bitwarden",
    "deskflow",
    "mozilla",
    "neovim",
    "rustdesk",
    "KDE",
    "flameshot-org",
    "keepassxreboot",
    "localsend",
    "zed-industries",
    "audacity",
    "OpenRCT2",
    "VSCodium",
    "syncthing",
];

fn word(rng: &mut Rng) -> String {
    let n = 2 + rng.below(2);
    let mut s: String = (0..n).map(|_| SYL[rng.below(SYL.len())]).collect();
    s[..1].make_ascii_uppercase();
    s
}

fn version(rng: &mut Rng) -> (String, String) {
    let (a, b, c) = (rng.below(30), rng.below(20), rng.below(10));
    let cur = format!("{a}.{b}.{c}");
    let avail = if rng.below(3) == 0 {
        format!("{a}.{}.0", b + 1)
    } else {
        cur.clone()
    };
    (cur, avail)
}

pub fn generate() -> Vec<App> {
    let mut rng = Rng::new(0x5EED_0F_A995);
    (0..APP_COUNT)
        .map(|id| {
            let name = if id % 7 == 0 {
                // A few non-ASCII names, to exercise search with IME input.
                format!(
                    "{}-{}",
                    word(&mut rng),
                    ["café", "Zürich", "東京", "Ωmega", "Łódź"][id % 5]
                )
            } else {
                word(&mut rng)
            };
            let owner = OWNERS[rng.below(OWNERS.len())].to_string();
            let kind = [Kind::Portable, Kind::Installer, Kind::Package][rng.below(3)];
            let category = rng.below(CATEGORIES.len());
            let (current, available) = version(&mut rng);
            let status = match rng.below(20) {
                0 => Status::Failed,
                1 | 2 => Status::NotInstalled,
                3 => Status::Skipped,
                _ if current != available => Status::Update,
                _ => Status::UpToDate,
            };
            App {
                id,
                name,
                owner,
                kind,
                category,
                current,
                available,
                status,
            }
        })
        .collect()
}

/// Smart-view membership, index into `SMART_VIEWS`.
pub fn in_view(app: &App, view: usize) -> bool {
    match view {
        0 => true,
        1 => matches!(app.status, Status::Update | Status::Downloading(_)),
        2 => app.status == Status::Failed,
        3 => app.status == Status::NotInstalled,
        4 => app.status == Status::Skipped,
        _ => true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Owner,
    Current,
    Available,
    Status,
}

pub fn compare(a: &App, b: &App, key: SortKey) -> std::cmp::Ordering {
    match key {
        SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        SortKey::Owner => a.owner.to_lowercase().cmp(&b.owner.to_lowercase()),
        SortKey::Current => a.current.cmp(&b.current),
        SortKey::Available => a.available.cmp(&b.available),
        SortKey::Status => a.status.rank().cmp(&b.status.rank()),
    }
    .then(a.id.cmp(&b.id))
}

/// Case-insensitive substring match on name or owner (Unicode-aware lowercase).
pub fn matches(app: &App, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let q = query.to_lowercase();
    app.name.to_lowercase().contains(&q) || app.owner.to_lowercase().contains(&q)
}

/// One coalesced progress update for one row (an engine `Progress` event).
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub id: usize,
    /// 0.0..=1.0; `None` means the download finished and the row is up to date.
    pub fraction: Option<f32>,
}

/// The fake engine: keeps `CONCURRENT_DOWNLOADS` downloads running, emitting a
/// progress event per active row every `TICK` (10 Hz per row). Each tick's
/// events go out as one batch, the way the GUI bridge (WP-O7) should apply
/// engine events: one model diff per frame, not one per event.
pub async fn simulate(tx: tokio::sync::mpsc::UnboundedSender<Vec<Progress>>) {
    let mut rng = Rng::new(42);
    let mut active: Vec<(usize, f32, f32)> = Vec::new(); // (id, progress, speed)
    let mut interval = tokio::time::interval(TICK);
    loop {
        interval.tick().await;
        while active.len() < CONCURRENT_DOWNLOADS {
            let id = rng.below(APP_COUNT);
            if active.iter().all(|a| a.0 != id) {
                active.push((id, 0.0, 0.005 + rng.unit() * 0.03));
            }
        }
        let mut batch = Vec::with_capacity(active.len());
        active.retain_mut(|(id, p, speed)| {
            *p += *speed;
            if *p >= 1.0 {
                batch.push(Progress {
                    id: *id,
                    fraction: None,
                });
                false
            } else {
                batch.push(Progress {
                    id: *id,
                    fraction: Some(*p),
                });
                true
            }
        });
        if tx.send(batch).is_err() {
            return;
        }
    }
}

//! Corpus oracle: annotations are in ORIGINAL screenshot pixels, independent of the manifest.
//! No HWND, mouse input, wall-clock sleeps or user override templates are used here.
use autoladle::{
    config::{AppConfig, UpgradeMode},
    engine::state_machine::{
        Action, ActionExecutor, ActionKind, AutomationEngine, Detection, VisionDetector,
    },
    error::{AppError, Result},
    vision::{FrameBuffer, cat_play::Axis, roi::Rect, template::TemplateCache},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::Path,
    sync::OnceLock,
    time::{Duration, Instant},
};

const TOP: u32 = 55;
// Five flash frames have a badged clipboard and prices but no badge on the recipe book.
const BADGED_CLIPBOARDS: &[u8] = &[2, 3, 4, 5, 6, 7, 9, 12, 13, 28, HUD_540, 46, 47, 48, 49, 50];
// Numeric keys are test-only: the matcher never sees a filename or corpus index.
const SNAIL: u8 = 30;
const BUTTERFLY: u8 = 31;
const MAIL: u8 = 32;
const FEED: u8 = 33;
const PLAY: u8 = 34;
const RECIPE: u8 = 35;
const DRAG_FIRST: u8 = 36;
const FEED_START: u8 = 42;
const FEED_NEXT: u8 = 43;
const FEED_DONE: u8 = 44;
const HUD_540: u8 = 45;
// One continuous private recording. Require every frame if any member is installed.
const SESSION_540: &[(u8, &str)] = &[
    (DRAG_FIRST, "client-1796033327836808900.png"),
    (37, "client-1796033328468860100.png"),
    (38, "client-1796033329093810900.png"),
    (39, "client-1796033329668039500.png"),
    (40, "client-1796033330593444200.png"),
    (41, "client-1796033331033009900.png"),
    (FEED_START, "client-1796033332039822300.png"),
    (FEED_NEXT, "client-1796033333708329600.png"),
    (FEED_DONE, "client-1796033335274056400.png"),
    (HUD_540, "client-1796033340492309200.png"),
];
const FIRST_JAR_FLASH: u8 = 46;
const TASK_540: u8 = 51;
const SESSION_JAR_TASK: &[(u8, &str)] = &[
    (FIRST_JAR_FLASH, "client-1796038278880409400.png"),
    (47, "client-1796038278960451500.png"),
    (48, "client-1796038279013980400.png"),
    (49, "client-1796038279086759100.png"),
    (50, "client-1796038279135463000.png"),
    (TASK_540, "client-1796038335721671800.png"),
];
const FROG_EDGE: u8 = 52;
const FROG_LOWER_PAN: u8 = 54;
const SESSION_FROG: &[(u8, &str)] = &[
    (FROG_EDGE, "client-1796042770067477300.png"),
    (53, "client-1796042771526448700.png"),
    (FROG_LOWER_PAN, "client-1796042778680660400.png"),
    (55, "client-1796042781459377300.png"),
];
const ROUND_TEN: &[(u8, &str)] = &[
    (56, "client-1796045233911696100.png"),
    (57, "client-1796046112397097800.png"),
    (58, "client-1796046135258357700.png"),
    (59, "client-1796046141480092600.png"),
    (60, "client-1796046151458207500.png"),
    (61, "client-1796046215865746300.png"),
    (62, "client-1796046218496417400.png"),
    (63, "client-1796046223697893400.png"),
    (64, "client-1796046226482916900.png"),
    (65, "client-1796046240998193600.png"),
];
const ROUND_ELEVEN: &[(u8, &str)] = &[
    (66, "client-1796129070468311100.png"),
    (67, "client-1796129085326828900.png"),
    (68, "client-1796129088608149000.png"),
    (69, "client-1796129094959422800.png"),
    (70, "client-1796129098105412600.png"),
    (71, "client-1796129100644017600.png"),
    (72, "client-1796129102810956800.png"),
    (73, "client-1796129106742875600.png"),
    (74, "client-1796129109348341800.png"),
    (75, "client-1796129114456666400.png"),
    (76, "client-1796129117017071000.png"),
    (77, "client-1796129122033829500.png"),
];
const SHUTTER_542: u8 = 78;
const HUD_542: u8 = 79;
const WECHAT_AUTH: u8 = 80;
const ROUND_TWELVE: &[(u8, &str)] = &[
    (SHUTTER_542, "client-1796133527558391200.png"),
    (HUD_542, "client-1796134923901434600.png"),
    (WECHAT_AUTH, "client-1796134933543982000.png"),
];
const COIN_BOX: u8 = 81;
const BARE_SHUTTER: u8 = 82;
const XMAS_SNAIL: u8 = 83;
const UPGRADE_HUD: u8 = 84;
const BALLOON_HUD: u8 = 85;
const ROUND_THIRTEEN: &[(u8, &str)] = &[
    (COIN_BOX, "client-1796202933519774200.png"),
    (BARE_SHUTTER, "client-1796202964615506600.png"),
    (XMAS_SNAIL, "client-1796217125569693500.png"),
    (UPGRADE_HUD, "client-1796217212641370300.png"),
    (BALLOON_HUD, "client-1796217301792633000.png"),
];
const NIGHT_FIRST: u8 = 86;
const NIGHT_NEXT: u8 = 87;
const ROUND_FOURTEEN: &[(u8, &str)] = &[
    (NIGHT_FIRST, "client-1796307020705383400.png"),
    (NIGHT_NEXT, "client-1796307026292278900.png"),
];
const COIN_RESULT: u8 = 88;
const AQUARIUM_SNAIL: u8 = 89;
const ROUND_FIFTEEN: &[(u8, &str)] = &[
    (COIN_RESULT, "client-1796309641847945900.png"),
    (AQUARIUM_SNAIL, "client-1796309730443012200.png"),
];
const FERRET_FIRST: u8 = 90;
const FERRET_SERVE_START: u8 = 91;
const FERRET_SERVE_BOWL: u8 = 92;
const FERRET_SERVE_END: u8 = 93;
const FERRET_UPGRADE: u8 = 94;
const ROUND_SIXTEEN: &[(u8, &str)] = &[
    (FERRET_FIRST, "client-1796357774806698000.png"),
    (FERRET_SERVE_START, "client-1796357782285493000.png"),
    (FERRET_SERVE_BOWL, "client-1796357782379262200.png"),
    (FERRET_SERVE_END, "client-1796357782463039900.png"),
    (FERRET_UPGRADE, "client-1796357800015077300.png"),
];
const XMAS_FAR: u8 = 95;
const XMAS_MID: u8 = 96;
const XMAS_FAR_CORE: BoxPx = (269, 677, 291, 689);
const XMAS_MID_CORE: BoxPx = (267, 766, 292, 781);
const ROUND_SEVENTEEN: &[(u8, &str)] = &[
    (XMAS_FAR, "client-1796363522469580800.png"),
    (XMAS_MID, "client-1796363538783933800.png"),
];
const TRAVEL_REWARDS: &[(u8, &str)] = &[
    (201, "client-1796375201288119300.png"),
    (204, "client-1796375204116336200.png"),
    (205, "client-1796375205421476500.png"),
    (207, "client-1796375207022799900.png"),
];
// Integer per mille: 102.5% must not be truncated to 102% or 103%.
const SCALES: [u32; 5] = [800, 1000, 1025, 1200, 1250];
const OPTIONAL: &[(u8, &str)] = &[
    (SNAIL, "client-1796020027313978700.png"),
    (BUTTERFLY, "client-1796020086291571400.png"),
    (MAIL, "client-1796018559185692800.png"),
    (FEED, "client-1796020059541202100.png"),
    (PLAY, "client-1796020040140477200.png"),
    (RECIPE, "client-1796029206527273800.png"),
];
fn filename(n: u8) -> String {
    if n == 1 {
        return "client.png".into();
    }
    OPTIONAL
        .iter()
        .chain(SESSION_540)
        .chain(SESSION_JAR_TASK)
        .chain(SESSION_FROG)
        .chain(ROUND_TEN)
        .chain(ROUND_ELEVEN)
        .chain(ROUND_TWELVE)
        .chain(ROUND_THIRTEEN)
        .chain(ROUND_FOURTEEN)
        .chain(ROUND_FIFTEEN)
        .chain(ROUND_SIXTEEN)
        .chain(ROUND_SEVENTEEN)
        .chain(TRAVEL_REWARDS)
        .find(|(key, _)| *key == n)
        .map_or_else(|| format!("client{n}.png"), |(_, name)| (*name).into())
}
const ROOT: &str = env!("CARGO_MANIFEST_DIR");
fn problem(s: impl Into<String>) -> AppError {
    AppError::Config(s.into())
}

// Decode private PNGs once, even when Cargo runs the tests in parallel. Only the
// read-only source pixels are shared; each replay owns its own matcher state.
type Frames = BTreeMap<u8, FrameBuffer>;
fn load_frames(root: &Path) -> Result<Option<Frames>> {
    let dir = root.join("captures");
    match fs::metadata(&dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            writeln!(
                io::stderr().lock(),
                "SKIP real capture replay: {} absent (synthetic tests are independent)",
                dir.display()
            )?;
            return Ok(None);
        }
        Err(e) => return Err(e.into()),
        Ok(m) if !m.is_dir() => return Err(problem("captures exists but is not a directory")),
        Ok(_) => {}
    }
    let mut frames = BTreeMap::new();
    let mut ids: Vec<_> = (1..=29)
        .filter(|n| *n != 27)
        .chain(OPTIONAL.iter().map(|&(n, _)| n))
        .collect();
    for session in [
        SESSION_540,
        SESSION_JAR_TASK,
        SESSION_FROG,
        ROUND_TEN,
        ROUND_ELEVEN,
        ROUND_TWELVE,
        ROUND_THIRTEEN,
        ROUND_FOURTEEN,
        ROUND_FIFTEEN,
        ROUND_SIXTEEN,
        ROUND_SEVENTEEN,
        TRAVEL_REWARDS,
    ] {
        let mut present = false;
        for (_, name) in session {
            present |= dir.join(name).try_exists()?;
        }
        if present {
            ids.extend(session.iter().map(|&(n, _)| n));
        }
    }
    for n in ids {
        let path = dir.join(filename(n));
        if (SNAIL..DRAG_FIRST).contains(&n) && !path.try_exists()? {
            continue;
        }
        let img = image::open(&path)
            .map_err(|e| problem(format!("required capture {}: {e}", path.display())))?
            .into_rgba8();
        let (w, h) = img.dimensions();
        assert_eq!(
            (w, h),
            match n {
                1..=10 => (521, 981),
                11..=29 => (522, 985),
                SNAIL..=RECIPE => (535, 1008),
                SHUTTER_542..=WECHAT_AUTH => (542, 1010),
                COIN_BOX | BARE_SHUTTER => (543, 1010),
                XMAS_SNAIL..=BALLOON_HUD => (546, 1010),
                NIGHT_FIRST..=FERRET_UPGRADE => (552, 1010),
                XMAS_FAR | XMAS_MID | 201 | 204 | 205 | 207 => (560, 1010),
                66..=77 => (541, 1010),
                _ => (540, 1010),
            },
            "client{n}"
        );
        let mut f = FrameBuffer {
            width: w,
            height: h,
            rgba: img.into_raw(),
            gray: Vec::new(),
        };
        assert!(f.refresh_gray());
        // Check actual plane alignment, not just a claimed crop height.
        let first = TOP as usize * w as usize;
        let rgba = f.rgba[4 * first..4 * (first + w as usize)].to_vec();
        let gray = f.gray[first..first + w as usize].to_vec();
        assert_eq!(f.strip_wechat_chrome(), TOP, "client{n}: toolbar");
        assert_eq!((f.width, f.height), (w, h - TOP));
        assert_eq!(&f.rgba[..4 * w as usize], rgba);
        assert_eq!(&f.gray[..w as usize], gray);
        assert_eq!(f.gray.len(), (w * (h - TOP)) as usize);
        assert_eq!(f.rgba.len(), 4 * f.gray.len());
        frames.insert(n, f);
    }
    assert_eq!(frames.range(..SNAIL).count(), 28);
    Ok(Some(frames))
}
fn stock_cache(root: &Path) -> Result<TemplateCache> {
    let mut cfg = AppConfig::load(&root.join("config.example.toml"))?.templates;
    cfg.manifest_path = root.join(cfg.manifest_path);
    // Personal samples must never silently fix a broken stock template.
    let empty = tempfile::tempdir()?;
    cfg.override_dir = empty.path().into();
    let cache = TemplateCache::load(&cfg)?;
    cache.validate_complete()?;
    Ok(cache)
}
struct Corpus {
    frames: &'static Frames,
    cache: TemplateCache,
}
impl Corpus {
    fn open() -> Result<Option<Self>> {
        static FRAMES: OnceLock<std::result::Result<Option<Frames>, String>> = OnceLock::new();
        let root = Path::new(ROOT);
        let Some(frames) = FRAMES
            .get_or_init(|| load_frames(root).map_err(|e| e.to_string()))
            .as_ref()
            .map_err(|e| problem(e.as_str()))?
        else {
            return Ok(None);
        };
        let cache = stock_cache(root)?;
        Ok(Some(Self { frames, cache }))
    }
    fn select(&mut self, n: u8) -> Result<(&FrameBuffer, &TemplateCache)> {
        let f = self
            .frames
            .get(&n)
            .ok_or_else(|| problem(format!("missing client{n}")))?;
        self.cache.prepare(f.width, f.height)?;
        Ok((f, &self.cache))
    }
}

#[test]
fn every_shipped_id_has_an_independent_corpus_label() -> Result<()> {
    // A newly shipped template must not bypass the corpus just by being absent
    // from LABELS. Conversely, a misspelled annotation must not pass as all misses.
    #[derive(serde::Deserialize)]
    struct Entries {
        templates: Vec<Id>,
    }
    #[derive(serde::Deserialize)]
    struct Id {
        id: String,
    }
    let entries: Entries = toml::from_str(&fs::read_to_string(
        Path::new(ROOT).join("assets/templates/manifest.toml"),
    )?)?;
    let declared: BTreeSet<_> = entries
        .templates
        .iter()
        .map(|row| row.id.as_str())
        .collect();
    let annotated: BTreeSet<_> = LABELS
        .iter()
        .chain(KITTY_LABELS)
        .chain(DAILY_LABELS)
        .map(|l| l.id)
        .collect();
    assert_eq!(
        annotated.len(),
        LABELS.len() + KITTY_LABELS.len() + DAILY_LABELS.len(),
        "duplicate annotation ID"
    );
    assert_eq!(
        annotated, declared,
        "annotate every default template across the entire corpus"
    );
    assert_eq!(annotated.len(), 103);
    Ok(())
}

// Half-open annotation; deliberately independent of manifest ROIs and click offsets.
type BoxPx = (u32, u32, u32, u32);
// Interior of the wooden face common to every pose, above the shelf.
const FERRET_FACE: BoxPx = (230, 903, 324, 926);
fn inside((l, t, r, b): BoxPx, x: u32, y: u32) -> bool {
    (l..r).contains(&x) && (t..b).contains(&y)
}
fn center(r: Rect) -> (u32, u32) {
    (r.x + r.width / 2, TOP + r.y + r.height / 2)
}
struct Label {
    id: &'static str,
    present: &'static [u8],
    area: BoxPx,
}
const fn label(id: &'static str, present: &'static [u8], area: BoxPx) -> Label {
    Label { id, present, area }
}
const LABELS: &[Label] = &[
    // Positive phases are covered by the December 17 map replay below.
    label("fairy_bottle", &[], (0, 0, 0, 0)),
    label("fairy_bottle_glow", &[], (0, 0, 0, 0)),
    label("fairy_bottle_reward_marker", &[], (0, 0, 0, 0)),
    // Positive frames are in santa_replay.rs; this still checks every negative here.
    label("santa_entry", &[], (0, 0, 0, 0)),
    label("santa_entity", &[], (0, 0, 0, 0)),
    label("santa_reward_marker", &[], (0, 0, 0, 0)),
    label("santa_reward_x2", &[], (0, 0, 0, 0)),
    label(
        "travel_entry",
        &[
            2, 3, 4, 5, 7, 9, 12, 13, 28, 45, 46, 47, 48, 49, 50, 52, 53, 54, 55, 56, 58, 59, 60,
            66, 67,
        ],
        (480, 538, 520, 574),
    ),
    label(
        "travel_list_marker",
        &[69, 71, 72, 77, 201, 204, 205, 207],
        (368, 290, 486, 396),
    ),
    label("travel_claim_btn", &[69], (359, 458, 450, 753)),
    label("travel_depart_btn", &[77], (359, 458, 450, 637)),
    label(
        "travel_refresh_ad_btn",
        &[69, 77, 207],
        (136, 820, 266, 866),
    ),
    label(
        "travel_refresh_free_btn",
        &[69, 77, 207],
        (286, 820, 416, 866),
    ),
    label("travel_in_progress", &[77], (359, 692, 450, 753)),
    label(
        "travel_reward_popup",
        &[70, 71, 72, 201, 204, 205],
        (225, 485, 315, 579),
    ),
    label(
        "travel_select_marker",
        &[73, 74, 75, 76],
        (215, 698, 325, 728),
    ),
    label(
        "travel_quick_select",
        &[73, 74, 75, 76],
        (283, 836, 404, 883),
    ),
    label(
        "travel_confirm_btn",
        &[73, 74, 75, 76],
        (141, 836, 262, 883),
    ),
    label("travel_selected_cancel", &[74, 76], (389, 374, 459, 411)),
    // The facility persists in frames 46..50; white rays obscure its arrow in all five.
    label(
        "upgrade",
        &[
            2,
            3,
            4,
            5,
            6,
            7,
            9,
            12,
            28,
            HUD_540,
            52,
            53,
            54,
            55,
            56,
            58,
            60,
            67,
            HUD_542,
            WECHAT_AUTH,
            UPGRADE_HUD,
            XMAS_SNAIL,
            BALLOON_HUD,
            FERRET_UPGRADE,
            XMAS_FAR,
            XMAS_MID,
        ],
        (56, 802, 82, 837),
    ),
    label(
        "collect_dishes",
        &[
            2,
            3,
            4,
            5,
            6,
            7,
            9,
            12,
            13,
            28,
            HUD_540,
            46,
            47,
            48,
            49,
            50,
            52,
            53,
            54,
            55,
            56,
            58,
            59,
            60,
            66,
            67,
            HUD_542,
            WECHAT_AUTH,
            XMAS_SNAIL,
            BALLOON_HUD,
            AQUARIUM_SNAIL,
            NIGHT_FIRST,
            FERRET_FIRST,
            FERRET_SERVE_START,
            FERRET_SERVE_BOWL,
            FERRET_SERVE_END,
            FERRET_UPGRADE,
            XMAS_FAR,
            XMAS_MID,
        ],
        (10, 965, 510, 985),
    ),
    // client28's clipboard has a coral badge at (494,174), just like client2.
    label("daily_mission", BADGED_CLIPBOARDS, (462, 166, 502, 206)),
    label("camera_mission", &[28], (461, 627, 503, 671)),
    label(
        "recipe_book",
        &[
            2,
            3,
            4,
            5,
            6,
            7,
            9,
            12,
            13,
            28,
            HUD_540,
            52,
            53,
            54,
            55,
            66,
            HUD_542,
            XMAS_SNAIL,
            BALLOON_HUD,
            FERRET_UPGRADE,
        ],
        (382, 820, 436, 883),
    ),
    // client13: level-up text covers the envelope; not an actionable banner.
    label("mail_banner", &[12, 28], (236, 185, 290, 237)),
    label("frog_prince", &[6, 7, 52, 53, 54, 55], (16, 343, 69, 397)),
    label(
        "butterfly",
        &[
            2,
            3,
            4,
            5,
            6,
            7,
            9,
            13,
            28,
            HUD_540,
            46,
            47,
            48,
            49,
            50,
            XMAS_SNAIL,
            NIGHT_FIRST,
            NIGHT_NEXT,
        ],
        (13, 350, 68, 459),
    ),
    label(
        "event_snail",
        &[
            2,
            3,
            4,
            5,
            28,
            66,
            67,
            XMAS_SNAIL,
            UPGRADE_HUD,
            BALLOON_HUD,
            AQUARIUM_SNAIL,
            XMAS_FAR,
            XMAS_MID,
        ],
        (11, 345, 70, 399),
    ),
    // Raw-client centers from the scene itself, not the left-rail icons. The
    // frog and snail have speech bubbles; the airborne yellow pair is above the snail.
    label("frog_entity", &[7, 52, 53, 54, 55], (255, 499, 268, 522)),
    label(
        "snail_entity",
        &[28, 67, XMAS_SNAIL, XMAS_FAR, XMAS_MID],
        (252, 493, 272, 524),
    ),
    label(
        "butterfly_entity",
        &[28, NIGHT_FIRST, NIGHT_NEXT],
        (245, 430, 258, 441),
    ),
    label("jar_fairy", &[12, 56], (86, 439, 466, 704)),
    label(
        "hot_air_balloon",
        &[12, BARE_SHUTTER, BALLOON_HUD],
        (61, 57, 450, 361),
    ),
    label(
        "recipe_bubble",
        &[5, 9, 13, BALLOON_HUD],
        (18, 269, 502, 872),
    ),
    label(
        "claim_reward",
        &[8, 10, 11, 12, 56, 29, 68, SNAIL, BUTTERFLY],
        (185, 544, 367, 701),
    ),
    label(
        "coin_box_title",
        &[COIN_BOX, COIN_RESULT],
        (166, 276, 376, 309),
    ),
    label("coin_box_marker", &[COIN_BOX], (202, 674, 343, 703)),
    label(
        "camera_shutter",
        &[24, SHUTTER_542, BARE_SHUTTER],
        (218, 717, 306, 750),
    ),
    // The download glyph remains visible under the client26 success overlay.
    label("camera_preview", &[25, 26], (45, 891, 112, 976)),
    label("task_claim", &[20, 22], (365, 274, 449, 720)),
    label("achievement_tab", &[20, 21, TASK_540], (261, 221, 463, 262)),
    label("recipe_upgrade_btn", &[18, RECIPE], (307, 784, 468, 846)),
    label("mail_claim_all", &[17, MAIL], (185, 711, 338, 774)),
    label("store_marker", &[14, 15], (48, 209, 241, 266)),
    label("settings_marker", &[16], (80, 215, 448, 617)),
    label("event_popup_marker", &[1], (67, 247, 448, 904)),
    label("task_marker", &[20, 21, TASK_540], (60, 213, 264, 262)),
    label("achievement_marker", &[22, 23], (260, 213, 463, 262)),
    label("recipe_marker", &[18, 19, RECIPE], (165, 742, 362, 786)),
    label("mail_marker", &[17, MAIL], (259, 242, 439, 289)),
    label("frog_reward_marker", &[8], (180, 437, 341, 503)),
    label(
        "butterfly_reward_marker",
        &[10, BUTTERFLY],
        (222, 473, 294, 536),
    ),
    label("offline_reward_entry", &[2, HUD_540], (211, 834, 297, 903)),
    label("offline_reward_marker", &[11], (174, 347, 350, 419)),
    label(
        "snail_reward_marker",
        &[29, SNAIL, 68],
        (177, 440, 347, 506),
    ),
    label(
        "jar_fairy_entry",
        &[3, 12, 46, 47, 48, 49, 50, 56],
        (256, 828, 331, 907),
    ),
    label(
        "ferret_treasure",
        &[
            FERRET_FIRST,
            FERRET_SERVE_START,
            FERRET_SERVE_BOWL,
            FERRET_SERVE_END,
            FERRET_UPGRADE,
        ],
        (214, 850, 337, 932),
    ),
    label("jar_reward_marker", &[12, 56], (176, 596, 412, 650)),
    label("jar_claim_reward", &[12, 56], (226, 641, 362, 697)),
    label(
        "cat_feed_marker",
        &[FEED, FEED_START, FEED_NEXT, FEED_DONE],
        (170, 287, 376, 319),
    ),
    label(
        "cat_feed_x2",
        &[FEED, FEED_START, FEED_NEXT],
        (147, 716, 279, 769),
    ),
    label(
        "cat_feed_normal",
        &[FEED, FEED_START, FEED_NEXT],
        (283, 716, 392, 769),
    ),
    label("cat_play_marker", &[PLAY], (120, 678, 416, 718)),
    label(
        "cat_play_drag_marker",
        &[DRAG_FIRST, 37, 38, 39, 40, 41, 65],
        (181, 678, 360, 721),
    ),
    label(
        "cat_gift_entry",
        &[2, 3, 4, 5, 58, 59, 60],
        (475, 502, 526, 553),
    ),
    label(
        "cat_play_entry",
        &[2, 3, 4, 5, 6, 7, 9, 28, 58, 59, 60],
        (461, 577, 520, 633),
    ),
    label(
        "wechat_auth_popup_marker",
        &[WECHAT_AUTH],
        (75, 516, 469, 551),
    ),
    label("invite_popup_marker", &[57], (182, 168, 357, 222)),
    label("cat_gift_select_marker", &[62], (205, 666, 336, 709)),
    label("cat_gift_claim_marker", &[63], (160, 666, 381, 709)),
    label("cat_gift_claim_all", &[63], (194, 714, 346, 775)),
    label("cat_gift_done_marker", &[64], (179, 211, 365, 249)),
    label("share_success", &[26], (63, 482, 458, 545)),
];

// Game coordinates. In particular none of the top zones include WeChat chrome.
fn percent_rect(f: &FrameBuffer, x: u32, y: u32, w: u32, h: u32) -> Rect {
    Rect {
        x: f.width * x / 100,
        y: f.height * y / 100,
        width: f.width * w / 100,
        height: f.height * h / 100,
    }
}
fn backdrops(f: &FrameBuffer) -> [Rect; 4] {
    [(3, 4, 4, 2), (92, 4, 4, 2), (3, 91, 6, 4), (90, 91, 6, 4)]
        .map(|(x, y, w, h)| percent_rect(f, x, y, w, h))
}
fn fixture(f: &FrameBuffer) -> FrameBuffer {
    FrameBuffer {
        width: f.width,
        height: f.height,
        rgba: f.rgba.clone(),
        gray: Vec::new(),
    }
}
fn paint(f: &mut FrameBuffer, r: Rect, rgb: [u8; 3]) {
    for y in r.y..r.y + r.height {
        for x in r.x..r.x + r.width {
            let i = ((y * f.width + x) * 4) as usize;
            f.rgba[i..i + 3].copy_from_slice(&rgb);
        }
    }
}

// Multiple instances are legal, but another lightning glyph elsewhere in the scene is not.
fn on_bubble(n: u8, x: u32, y: u32) -> bool {
    let centers: &[(u32, u32)] = match n {
        5 => &[(115, 322), (420, 631)],
        9 => &[(443, 688), (177, 801), (417, 829)],
        13 => &[(270, 340)],
        BALLOON_HUD => &[(242, 911)],
        _ => &[],
    };
    centers
        .iter()
        .any(|&(cx, cy)| cx.abs_diff(x).pow(2) + cy.abs_diff(y).pow(2) <= 20 * 20)
}
// Recognition still has to find a real price coin, even though dispatch targets slot one.
fn on_shelf_coin(n: u8, x: u32, y: u32) -> bool {
    let (first, pitch, height) = match n {
        FERRET_FIRST..=FERRET_UPGRADE => (34, 64, 1010),
        XMAS_FAR | XMAS_MID => (38, 63, 1010),
        NIGHT_FIRST | AQUARIUM_SNAIL => (30, 72, 1010),
        HUD_540..=50
        | FROG_EDGE..=60
        | 66
        | 67
        | HUD_542
        | WECHAT_AUTH
        | XMAS_SNAIL
        | BALLOON_HUD => (27, 64, 1010),
        1..=10 => (29, 62, 981),
        _ => (26, 62, 985),
    };
    let occupied = match n {
        FERRET_FIRST => 7,
        FIRST_JAR_FLASH..=50 | FERRET_UPGRADE => 6,
        NIGHT_FIRST | AQUARIUM_SNAIL | FERRET_SERVE_START..=FERRET_SERVE_END => 2,
        _ => 8,
    };
    (0..occupied).any(|slot| x.abs_diff(first + pitch * slot) <= 10)
        && (height - 14..height - 3).contains(&y)
}

// Exact rectangles of the pictured controls, in the original uncropped client.
fn facility_core(original: &FrameBuffer) -> BoxPx {
    let scale = (f64::from(original.width) / 522.).min(f64::from(original.height) / 930.);
    let px = |n: u32| (f64::from(n) * scale).round() as u32;
    let bottom = original.height + TOP;
    (px(24), bottom - px(164), px(66), bottom - px(119))
}

fn area(n: u8, l: &Label) -> BoxPx {
    match (n, l.id) {
        (FERRET_SERVE_START, "ferret_treasure") => (216, 850, 338, 932),
        (FERRET_SERVE_BOWL, "ferret_treasure") => (217, 848, 340, 932),
        (FERRET_SERVE_END, "ferret_treasure") => (213, 851, 337, 932),
        (FERRET_UPGRADE, "ferret_treasure") => (217, 848, 339, 932),
        (FERRET_FIRST, "collect_dishes") => (27, 992, 423, 1009),
        (FERRET_SERVE_START..=FERRET_SERVE_END, "collect_dishes") => (26, 992, 106, 1009),
        (FERRET_UPGRADE, "collect_dishes") => (25, 992, 363, 1009),
        (XMAS_FAR, "collect_dishes") => (31, 991, 110, 1010),
        (XMAS_MID, "collect_dishes") => (31, 991, 425, 1010),
        (XMAS_FAR | XMAS_MID, "upgrade") => (58, 830, 84, 856),
        (XMAS_FAR, "snail_entity") => (263, 655, 297, 691),
        (XMAS_MID, "snail_entity") => (253, 733, 307, 783),
        (FERRET_UPGRADE, "upgrade") => (60, 831, 83, 854),
        (FERRET_UPGRADE, "recipe_book") => (409, 850, 464, 903),
        (NIGHT_FIRST | NIGHT_NEXT, "butterfly") => (23, 367, 59, 397),
        (NIGHT_FIRST, "butterfly_entity") => (281, 509, 298, 522),
        (NIGHT_NEXT, "butterfly_entity") => (262, 501, 278, 513),
        (NIGHT_FIRST | AQUARIUM_SNAIL, "collect_dishes") => (23, 993, 111, 1009),
        (
            66 | 67 | XMAS_SNAIL..=BALLOON_HUD | AQUARIUM_SNAIL | XMAS_FAR | XMAS_MID,
            "event_snail",
        ) => (20, 364, 66, 404),
        (BARE_SHUTTER, "camera_shutter") => (225, 775, 319, 867),
        (BARE_SHUTTER, "hot_air_balloon") => (119, 136, 192, 198),
        (BALLOON_HUD, "hot_air_balloon") => (230, 188, 313, 250),
        (BALLOON_HUD, "recipe_bubble") => (219, 888, 266, 933),
        (XMAS_SNAIL, "snail_entity") => (219, 634, 281, 694),
        (XMAS_SNAIL, "butterfly") => (17, 420, 65, 465),
        (XMAS_SNAIL | BALLOON_HUD, "collect_dishes") => (12, 989, 538, 1010),
        (2..=5, "travel_entry") => (462, 416, 502, 452),
        (7 | 9 | 28, "travel_entry") => (462, 469, 504, 507),
        (12 | 13, "travel_entry") => (463, 524, 504, 560),
        (58..=60, "travel_entry") => (478, 427, 520, 464),
        (SHUTTER_542, "camera_shutter") => (227, 737, 316, 766),
        (67, "snail_entity") => (245, 493, 297, 542),
        (68, "claim_reward") => (204, 565, 338, 621),
        (66 | 67 | HUD_542 | WECHAT_AUTH, "collect_dishes") => (12, 989, 530, 1010),
        (56, "claim_reward" | "jar_claim_reward") => (235, 656, 370, 715),
        (56, "jar_fairy_entry") => (270, 880, 326, 920),
        (HUD_540, "offline_reward_entry") => (220, 851, 311, 929),
        (HUD_540..=50 | FROG_EDGE..=60, "collect_dishes") => (13, 991, 525, 1010),
        (
            HUD_540 | FROG_EDGE..=60 | 67 | HUD_542 | WECHAT_AUTH | XMAS_SNAIL..=BALLOON_HUD,
            "upgrade",
        ) => (57, 829, 84, 857),
        (HUD_540..=50, "daily_mission") => (480, 174, 519, 208),
        (HUD_540 | FROG_EDGE..=55 | 66 | HUD_542 | XMAS_SNAIL | BALLOON_HUD, "recipe_book") => {
            (398, 849, 450, 901)
        }
        (FIRST_JAR_FLASH..=50, "jar_fairy_entry") => (261, 850, 338, 930),
        (FROG_EDGE..=55, "frog_prince") => (24, 361, 59, 402),
        (FROG_LOWER_PAN, "frog_entity") => (252, 504, 291, 571),
        (FROG_EDGE..=55, "frog_entity") => (252, 731, 291, 796),
        (TASK_540, "achievement_tab") => (270, 225, 475, 268),
        (TASK_540, "task_marker") => (65, 219, 271, 269),
        (8 | 10 | 29, "claim_reward") => (193, 546, 328, 609),
        (11, "claim_reward") => (192, 612, 330, 674),
        (12, "claim_reward" | "jar_claim_reward") => (225, 641, 363, 698),
        (SNAIL, "claim_reward") => (202, 565, 334, 618),
        (BUTTERFLY, "claim_reward") => (202, 567, 334, 620),
        (SNAIL, "snail_reward_marker") => (193, 447, 344, 491),
        (BUTTERFLY, "butterfly_reward_marker") => (244, 508, 292, 537),
        (RECIPE, "recipe_marker") => (174, 765, 364, 805),
        (RECIPE, "recipe_upgrade_btn") => (320, 813, 467, 864),
        (MAIL, "mail_marker") => (268, 252, 449, 296),
        (MAIL, "mail_claim_all") => (197, 740, 347, 786),
        _ => l.area,
    }
}
// Insets measured independently on the raw PNGs. Detection may use the glyph
// on the left; the complete clickable rectangle must land in the button core.
fn recipe_core(n: u8) -> BoxPx {
    if n == RECIPE {
        (368, 820, 419, 858)
    } else {
        (357, 801, 410, 837)
    }
}
fn scaled(f: &FrameBuffer, permille: u32) -> Result<FrameBuffer> {
    let src = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(f.width, f.height, &f.rgba[..])
        .ok_or_else(|| problem("bad source RGBA"))?;
    let w = (f.width * permille + 500) / 1000;
    let h = (f.height * permille + 500) / 1000;
    let resized = image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle);
    let mut out = FrameBuffer {
        width: w,
        height: h,
        rgba: resized.into_raw(),
        gray: Vec::new(),
    };
    assert!(out.refresh_gray());
    Ok(out)
}
// Inverse projection uses the actual rounded raster dimensions. Add the source
// toolbar once, AFTER unscaling the pure canvas (not a 55px synthetic toolbar).
fn original_point(x: u32, y: u32, f: &FrameBuffer, original: &FrameBuffer) -> (u32, u32) {
    (
        (x * original.width + f.width / 2) / f.width,
        TOP + (y * original.height + f.height / 2) / f.height,
    )
}
// Distinct from grass (142,186,129), the frog has olive skin (162,183,118)
// and a pale belly (195,212,183). Allow bilinear blends of skin, belly and
// shaded edges. Restricting both chroma differences excludes the nearby lawn,
// white speech balloon and dark outline even in the same head/torso crop.
fn frog_skin(rgb: &[u8]) -> bool {
    let (r, g, b) = (i16::from(rgb[0]), i16::from(rgb[1]), i16::from(rgb[2]));
    (135..=203).contains(&r) && (2..=30).contains(&(g - r)) && (7..=54).contains(&(r - b))
}

fn frog_click_pixels(n: u8, action: Rect, f: &FrameBuffer, original: &FrameBuffer) -> Result<()> {
    // Raw client-pixel annotations of the torso; the crown, ground and balloon
    // are outside these vertical bounds. Check the color on both rasters.
    let torso = match n {
        7 => (254, 510, 269, 523),
        FROG_LOWER_PAN => (253, 529, 288, 565),
        FROG_EDGE | 53 | 55 => (253, 752, 288, 790),
        _ => return Err(problem(format!("missing frog body annotation for {n}"))),
    };
    for y in action.y..action.y + action.height {
        for x in action.x..action.x + action.width {
            let (rx, ry) = original_point(x, y, f, original);
            let scaled_index = ((y * f.width + x) * 4) as usize;
            let raw_index = (((ry - TOP) * original.width + rx) * 4) as usize;
            let pixel = &f.rgba[scaled_index..scaled_index + 3];
            if !inside(torso, rx, ry)
                || !frog_skin(pixel)
                || !frog_skin(&original.rgba[raw_index..raw_index + 3])
            {
                return Err(problem(format!(
                    "{} ({}x{}): frog action {action:?} includes non-body pixel ({x},{y}) {pixel:?}, raw ({rx},{ry})",
                    filename(n),
                    f.width,
                    f.height
                )));
            }
        }
    }
    Ok(())
}

fn inside_safe_scene(f: &FrameBuffer, rect: Rect) -> bool {
    rect.width > 0
        && rect.height > 0
        && rect.x * 100 >= 14 * f.width
        && (rect.x + rect.width) * 100 <= 86 * f.width
        && rect.y * 100 >= 16 * f.height
        && (rect.y + rect.height) * 100 <= 82 * f.height
}

// Each scale has its own calibration/cache; private PNGs stay decoded only once.
fn inspect_scale(frames: &Frames, permille: u32) -> Result<(usize, usize, Vec<String>)> {
    let mut cache = stock_cache(Path::new(ROOT))?;
    let mut mistakes = Vec::new();
    let mut positives = 0;
    let mut negatives = 0;
    for (&n, original) in frames {
        let pct = f64::from(permille) / 10.;
        let resized;
        let frame = if permille == 1000 {
            original
        } else {
            resized = scaled(original, permille)?;
            &resized
        };
        cache.prepare(frame.width, frame.height)?;
        assert!(
            cache.detect("baby_kitty_nest", frame).is_none(),
            "false nest on {} @ {pct}%",
            filename(n)
        );
        let project =
            |r: Rect| original_point(r.x + r.width / 2, r.y + r.height / 2, frame, original);
        for l in LABELS {
            let hit = cache.detect_scored(l.id, frame);
            let expected = l.present.contains(&n);
            if expected {
                positives += 1;
            } else {
                negatives += 1;
            }
            if expected != hit.is_some() {
                mistakes.push(format!(
                    "{} @ {pct}% / {}: expected {expected}, got {hit:?}",
                    filename(n),
                    l.id
                ));
            } else if let Some((r, score)) = hit {
                if n >= SNAIL || l.id == "claim_reward" {
                    println!(
                        "{} @ {pct}% / {}: score {score:.4} {r:?}",
                        filename(n),
                        l.id
                    );
                }
                let (x, y) = project(r);
                let bounds = area(n, l);
                if !inside(bounds, x, y) || (l.id == "recipe_bubble" && !on_bubble(n, x, y)) {
                    mistakes.push(format!(
                        "{} @ {pct}% / {}: hit center ({x},{y}) outside {bounds:?}",
                        filename(n),
                        l.id
                    ));
                }
                let action = cache.action_rect(l.id, r).ok_or_else(|| {
                    problem(format!(
                        "{} @ {pct}%: {} target escapes canvas",
                        filename(n),
                        l.id
                    ))
                })?;
                if matches!(
                    l.id,
                    "cat_gift_entry"
                        | "cat_play_entry"
                        | "cat_gift_claim_all"
                        | "recipe_bubble"
                        | "hot_air_balloon"
                ) {
                    let (x1, y1) = original_point(action.x, action.y, frame, original);
                    let (x2, y2) = original_point(
                        action.x + action.width - 1,
                        action.y + action.height - 1,
                        frame,
                        original,
                    );
                    let core = match l.id {
                        "cat_gift_entry" if n >= 58 => (478, 545, 517, 585),
                        "cat_gift_entry" => (462, 530, 503, 570),
                        "cat_play_entry" => bounds,
                        "cat_gift_claim_all" => (192, 714, 348, 773),
                        _ => (0, 0, original.width, original.height + TOP),
                    };
                    if !(inside(core, x1, y1) && inside(core, x2, y2))
                        || (matches!(l.id, "recipe_bubble" | "hot_air_balloon")
                            && (100 * action.x < 14 * frame.width
                                || 100 * (action.x + action.width) > 86 * frame.width))
                    {
                        mistakes.push(format!(
                            "{} @ {pct}% / {}: action ({x1},{y1})..({x2},{y2}) outside safe area",
                            filename(n),
                            l.id
                        ));
                    }
                }
                if matches!(l.id, "frog_entity" | "snail_entity" | "butterfly_entity")
                    && !(inside_safe_scene(frame, r) && inside_safe_scene(frame, action))
                {
                    mistakes.push(format!("{} @ {pct}% / {} outside playable scene: detection {r:?}, action {action:?}", filename(n), l.id));
                }
                if l.id == "frog_entity"
                    && let Err(e) = frog_click_pixels(n, action, frame, original)
                {
                    mistakes.push(e.to_string());
                }
                if l.id == "collect_dishes" && !on_shelf_coin(n, x, y) {
                    mistakes.push(format!(
                        "{} @ {pct}%: ({x},{y}) misses the shelf coins",
                        filename(n)
                    ));
                }
                if matches!(
                    l.id,
                    "event_snail"
                        | "upgrade"
                        | "recipe_upgrade_btn"
                        | "travel_entry"
                        | "recipe_book"
                        | "jar_fairy_entry"
                        | "ferret_treasure"
                        | "achievement_tab"
                        | "offline_reward_entry"
                        | "claim_reward"
                        | "jar_claim_reward"
                        | "cat_feed_x2"
                        | "cat_feed_normal"
                        | "mail_claim_all"
                ) {
                    let bounds = match l.id {
                        "upgrade" => facility_core(original),
                        "event_snail" if n <= 28 => (33, 369, 53, 381),
                        "event_snail" => (34, 388, 54, 401),
                        "ferret_treasure" => FERRET_FACE,
                        "recipe_upgrade_btn" => recipe_core(n),
                        "jar_fairy_entry" if n >= FIRST_JAR_FLASH => (270, 883, 325, 918),
                        "jar_fairy_entry" => (266, 859, 317, 896),
                        "recipe_book" if n == FERRET_UPGRADE => (416, 858, 450, 897),
                        "recipe_book" if matches!(n, XMAS_SNAIL | BALLOON_HUD) => {
                            (409, 858, 444, 897)
                        }
                        "recipe_book" if n == HUD_540 || n >= FROG_EDGE => (402, 859, 438, 896),
                        "recipe_book" => (388, 836, 423, 873),
                        _ => bounds,
                    };
                    let (x1, y1) = original_point(action.x, action.y, frame, original);
                    let (x2, y2) = original_point(
                        action.x + action.width - 1,
                        action.y + action.height - 1,
                        frame,
                        original,
                    );
                    if !(inside(bounds, x1, y1) && inside(bounds, x2, y2)) {
                        mistakes.push(format!("{} @ {pct}% / {}: actionable corners ({x1},{y1})..({x2},{y2}) outside {bounds:?}",filename(n),l.id));
                    }
                }
            }
        }
    }
    Ok((positives, negatives, mistakes))
}
#[test]
fn night_butterfly_follow_up_and_claim_at_each_scale() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    // client10 is the butterfly reward page in the required base corpus.
    const REWARD: u8 = 10;
    let mut cfg = isolated();
    cfg.features.auto_random_events = true;
    cfg.random_events.butterfly = true;
    cfg.privileges.ad_free_pass = true;
    for &(n, _) in ROUND_FOURTEEN {
        let Some(original) = corpus.frames.get(&n) else {
            continue;
        };
        let popup = corpus
            .frames
            .get(&REWARD)
            .ok_or_else(|| problem("missing butterfly reward capture"))?;
        for scale in SCALES {
            let scene = scaled(original, scale)?;
            let reward = scaled(popup, scale)?;
            let mut engine = AutomationEngine::new();
            let now = Instant::now();
            for (ms, id, frame, source, key) in [
                (0, Some("butterfly"), &scene, original, n),
                (899, None, &scene, original, n),
                (900, Some("butterfly_entity"), &scene, original, n),
                (901, Some("claim_reward"), &reward, popup, REWARD),
            ] {
                corpus.cache.prepare(frame.width, frame.height)?;
                if key == REWARD {
                    assert!(
                        corpus
                            .cache
                            .detect("butterfly_reward_marker", frame)
                            .is_some()
                    );
                }
                let action = observe(
                    &mut engine,
                    &cfg,
                    frame,
                    &corpus.cache,
                    now + Duration::from_millis(ms),
                )?;
                assert_eq!(
                    action.map(|a| a.id),
                    id,
                    "{} @ {scale}, {ms} ms",
                    filename(n)
                );
                if let Some(a) = action {
                    assert_eq!(a.kind, ActionKind::Click);
                    let label = LABELS
                        .iter()
                        .find(|l| l.id == a.id)
                        .ok_or_else(|| problem(a.id))?;
                    for (x, y) in [
                        (a.x, a.y),
                        (a.bounds.x, a.bounds.y),
                        (
                            a.bounds.x + a.bounds.width - 1,
                            a.bounds.y + a.bounds.height - 1,
                        ),
                    ] {
                        let (cx, cy) = original_point(x, y, frame, source);
                        assert!(
                            inside(area(key, label), cx, cy),
                            "{} @ {scale}: {} ({cx},{cy})",
                            filename(n),
                            a.id
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn dynamic_butterfly_across_real_corpus() -> Result<()> {
    let Some(corpus) = Corpus::open()? else {
        return Ok(());
    };
    let mut hits = 0;
    let mut misses = 0;
    let label = LABELS
        .iter()
        .find(|l| l.id == "butterfly_entity")
        .ok_or_else(|| problem("missing butterfly label"))?;
    for (&n, original) in corpus.frames {
        for scale in SCALES {
            let frame = scaled(original, scale)?;
            let hit = autoladle::vision::butterfly::locate(&frame);
            assert_eq!(
                hit.is_some(),
                label.present.contains(&n),
                "{} @ {scale}: {hit:?}",
                filename(n)
            );
            if let Some(r) = hit {
                hits += 1;
                let bounds = if n == 28 {
                    (243, 429, 273, 442)
                } else {
                    area(n, label)
                };
                assert!(inside_safe_scene(&frame, r));
                for (x, y) in [(r.x, r.y), (r.x + r.width - 1, r.y + r.height - 1)] {
                    let (cx, cy) = original_point(x, y, &frame, original);
                    assert!(
                        inside(bounds, cx, cy),
                        "{} @ {scale}: ({cx},{cy}) outside {bounds:?}",
                        filename(n)
                    );
                }
            } else {
                misses += 1;
            }
        }
    }
    println!("dynamic butterfly: {hits} hits, {misses} true negatives, 0 false positives");
    Ok(())
}
#[test]
fn real_corpus_recognition_and_click_geometry() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let mut positives = 0;
    let mut negatives = 0;
    let mut mistakes = Vec::new();
    std::thread::scope(|scope| -> Result<()> {
        let mut jobs = Vec::new();
        let frames = corpus.frames;
        for permille in SCALES {
            jobs.push(
                std::thread::Builder::new()
                    .name(format!("matrix-{permille}"))
                    .spawn_scoped(scope, move || inspect_scale(frames, permille))?,
            );
        }
        for job in jobs {
            let (hits, misses, report) = job
                .join()
                .map_err(|_| problem("matrix worker failed; see test output"))??;
            positives += hits;
            negatives += misses;
            mistakes.extend(report);
        }
        Ok(())
    })?;
    assert_eq!(
        positives + negatives,
        SCALES.len() * corpus.frames.len() * LABELS.len()
    );
    writeln!(
        io::stderr().lock(),
        "matrix: {positives} expected hits + {negatives} expected misses; {} disagreements",
        mistakes.len()
    )?;
    assert!(
        mistakes.is_empty(),
        "real corpus disagreements:\n{}",
        mistakes.join("\n")
    );
    // Desaturate only the badge, preserving its luma. Recognition must fail even
    // though the same icon/tab artwork is still present at precisely the same place.
    for (n, id, x, y) in [
        (28, "daily_mission", 494, 174),
        (28, "recipe_book", 421, 842),
        (28, "camera_mission", 497, 635),
        (20, "achievement_tab", 422, 225),
        (21, "achievement_tab", 422, 225),
        (TASK_540, "achievement_tab", 435, 229),
    ] {
        if !corpus.frames.contains_key(&n) {
            continue;
        }
        let (original, _) = corpus.select(n)?;
        let mut f = fixture(original);
        for yy in y - 7..=y + 7 {
            for xx in x - 7..=x + 7 {
                let i = ((yy - TOP) * f.width + xx) as usize;
                f.rgba[4 * i..4 * i + 3].fill(original.gray[i]);
            }
        }
        assert!(f.refresh_gray());
        for scale in SCALES {
            let resized = scaled(&f, scale)?;
            corpus.cache.prepare(resized.width, resized.height)?;
            assert!(
                corpus.cache.detect(id, &resized).is_none(),
                "{} @ {scale}‰: {id} survived badge desaturation",
                filename(n)
            );
        }
    }
    Ok(())
}

// Exercise the public production matcher + offset contract. The executor records input
// instead of sending it. A tick must return exactly what it dispatched (including None).
struct RealDetector<'a>(&'a TemplateCache);
impl VisionDetector for RealDetector<'_> {
    fn count(&mut self, f: &FrameBuffer, id: &'static str) -> Result<usize> {
        Ok(self.0.count(id, f))
    }
    fn detect(&mut self, f: &FrameBuffer, id: &'static str) -> Result<Option<Detection>> {
        let Some(raw) = self.0.detect(id, f) else {
            return Ok(None);
        };
        let rect = self
            .0
            .action_rect(id, raw)
            .ok_or_else(|| problem(format!("empty action rect: {id}")))?;
        Ok(Some(Detection {
            rect,
            requires_ad_free: self.0.requires_ad_free(id),
        }))
    }
}
#[derive(Default)]
struct Recorder(Option<Action>);
impl ActionExecutor for Recorder {
    fn execute(&mut self, a: Action, _config: &AppConfig) -> Result<()> {
        assert!(
            self.0.replace(a).is_none(),
            "two inputs for one observation"
        );
        Ok(())
    }
}
fn isolated() -> AppConfig {
    let mut c = AppConfig::default();
    c.features.auto_upgrade = false;
    c.features.auto_collect_dishes = false;
    c.features.auto_recipe_upgrade = false;
    c.features.auto_daily_tasks = false;
    c.features.auto_random_events = false;
    c.tasks.travel_agency = false;
    c.tasks.baby_kitty_home = false;
    c.tasks.achievement = false;
    c.tasks.daily_mission = false;
    c.tasks.mail_or_gift = false;
    c.random_events.cat_play = false;
    c.random_events.cat_gift = false;
    c.random_events.hot_air_balloon = false;
    c.random_events.camera_mission = false;
    c.random_events.recipe_bubble = false;
    c
}
struct Flow<'a> {
    corpus: &'a mut Corpus,
    engine: AutomationEngine,
    origin: Instant,
    c: AppConfig,
}
impl<'a> Flow<'a> {
    fn new(corpus: &'a mut Corpus) -> Self {
        Self {
            corpus,
            engine: AutomationEngine::new(),
            origin: Instant::now(),
            c: isolated(),
        }
    }
    fn tick(&mut self, n: u8, ms: u64) -> Result<Option<Action>> {
        let (f, cache) = self.corpus.select(n)?;
        let mut sink = Recorder::default();
        let now = self.origin + Duration::from_millis(ms);
        // Record and acknowledge at the simulated instant, so a slow recognition
        // pass cannot shift a ten- or 45-second boundary in this replay.
        let a = if let Some(plan) =
            self.engine
                .plan(&self.c, f, &mut RealDetector(cache), now, true)?
        {
            let result = sink.execute(plan.action(), &self.c);
            self.engine.finish_at(plan, result, now)?
        } else {
            None
        };
        assert_eq!(sink.0, a, "client{n} @ {ms}ms");
        if let Some(act) = a {
            let r = act.bounds;
            assert!(
                r.width > 0
                    && r.height > 0
                    && r.x + r.width <= f.width
                    && r.y + r.height <= f.height
            );
            assert!(
                inside((r.x, r.y, r.x + r.width, r.y + r.height), act.x, act.y),
                "sample escapes target: {act:?}"
            );
        }
        Ok(a)
    }
    fn reject(&mut self, n: u8, ms: u64, id: &str) -> Result<()> {
        struct Blocked(Option<Action>);
        impl ActionExecutor for Blocked {
            fn execute(&mut self, a: Action, _config: &AppConfig) -> Result<()> {
                assert!(self.0.replace(a).is_none());
                Err(problem("simulated pointer guard rejection"))
            }
        }
        let (f, cache) = self.corpus.select(n)?;
        let mut blocked = Blocked(None);
        let result = self.engine.step(
            &self.c,
            f,
            &mut RealDetector(cache),
            &mut blocked,
            self.origin + Duration::from_millis(ms),
        );
        assert!(result.is_err(), "pointer guard failure was swallowed");
        assert_eq!(
            blocked.0.map(|a| a.id),
            Some(id),
            "incorrect attempted action"
        );
        Ok(())
    }
    fn action(&mut self, n: u8, ms: u64) -> Result<Action> {
        self.tick(n, ms)?
            .ok_or_else(|| problem(format!("expected input on client{n} at {ms}ms, got None")))
    }
    fn click(&mut self, n: u8, ms: u64, id: &str) -> Result<Action> {
        self.target(n, ms, id, ActionKind::Click)
    }
    fn target(&mut self, n: u8, ms: u64, id: &str, kind: ActionKind) -> Result<Action> {
        let a = self.action(n, ms)?;
        assert_eq!((a.kind, a.id), (kind, id), "client{n} @ {ms}ms");
        assert_eq!(a.hold_ms, None, "{id}: unexpected fixed hold duration");
        if let Some(l) = LABELS.iter().find(|l| l.id == id)
            && id != "collect_dishes"
        {
            assert!(
                if id == "camera_shutter" {
                    in_shutter_core(n, a.x, a.y + TOP)
                } else if id == "upgrade" {
                    inside(facility_core(&self.corpus.frames[&n]), a.x, a.y + TOP)
                } else {
                    inside(area(n, l), a.x, a.y + TOP)
                },
                "client{n}: {a:?} outside {:?}",
                l.area
            );
        }
        Ok(a)
    }
    fn backdrop(&mut self, n: u8, ms: u64) -> Result<()> {
        let a = self.action(n, ms)?;
        assert_eq!(
            a.kind,
            ActionKind::ClickBackdrop,
            "client{n} unexpectedly pressed {}",
            a.id
        );
        if n == 26 {
            assert_eq!(
                a.id, "share_success",
                "success toast takes precedence over still-visible preview"
            );
        }
        let f = self
            .corpus
            .frames
            .get(&n)
            .ok_or_else(|| problem("missing panel"))?;
        assert!(
            backdrops(f)[..if matches!(n, 25 | 26) { 2 } else { 4 }].contains(&a.bounds),
            "client{n}: unsafe dismissal rectangle: {a:?}"
        );
        assert!(a.hold_ms.is_none());
        Ok(())
    }
    fn idle(&mut self, n: u8, ms: u64) -> Result<()> {
        assert_eq!(self.tick(n, ms)?, None, "client{n} @ {ms}ms");
        Ok(())
    }
}

// Replay an in-memory derivative through the same recognizer and actual decision
// logic. Keeping fixtures local avoids contaminating the 28 pristine source frames.
fn observe(
    engine: &mut AutomationEngine,
    c: &AppConfig,
    f: &FrameBuffer,
    cache: &TemplateCache,
    now: Instant,
) -> Result<Option<Action>> {
    let mut sink = Recorder::default();
    let result = engine.step(c, f, &mut RealDetector(cache), &mut sink, now)?;
    assert_eq!(result, sink.0);
    Ok(result)
}

#[test]
fn mailbox_varied_contents_and_immediate_close_after_claim() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let (f, cache) = corpus.select(17)?;
    let tab = cache
        .detect("mail_marker", f)
        .ok_or_else(|| problem("no mailbox tab"))?;
    let mut c = isolated();
    c.features.auto_daily_tasks = true;
    c.tasks.mail_or_gift = true;
    let mut engine = AutomationEngine::new();
    let now = Instant::now();
    let i = (f.width * (550 - TOP) + 140) as usize * 4;
    let paper = [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]];
    // client17 has two rows. Remove only the second; a claim is still possible.
    let mut mail = fixture(f);
    paint(
        &mut mail,
        Rect {
            x: 86,
            y: 381 - TOP,
            width: 351,
            height: 98,
        },
        paper,
    );
    assert!(mail.refresh_gray());
    assert_eq!(cache.detect("mail_marker", &mail), Some(tab));
    let a = observe(&mut engine, &c, &mail, cache, now)?
        .ok_or_else(|| problem("no claim on one row"))?;
    assert_eq!((a.id, a.kind), ("mail_claim_all", ActionKind::Click));
    // No rows, no claim button. Tab artwork is unchanged, just as on a count change.
    paint(
        &mut mail,
        Rect {
            x: 85,
            y: 290 - TOP,
            width: 352,
            height: 485,
        },
        paper,
    );
    assert!(mail.refresh_gray());
    assert_eq!(cache.detect("mail_marker", &mail), Some(tab));
    assert!(cache.detect("mail_claim_all", &mail).is_none());
    let close = observe(
        &mut engine,
        &c,
        &mail,
        cache,
        now + Duration::from_millis(1),
    )?
    .ok_or_else(|| problem("empty mailbox stuck in retry cooldown"))?;
    assert_eq!(
        (close.id, close.kind),
        ("mail_marker", ActionKind::ClickBackdrop)
    );
    assert!(backdrops(&mail).contains(&close.bounds));
    Ok(())
}

#[test]
fn real_panels_select_first_safe_zone_and_photos_never_use_lower_zones() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let c = isolated(); // mail feature off: the proper mailbox action is dismissal.
    let now = Instant::now();
    for (n, id, allowed) in [
        (17, "mail_marker", 4),
        (25, "camera_preview", 2),
        (26, "share_success", 2),
    ] {
        let (f, cache) = corpus.select(n)?;
        let regions = backdrops(f);
        for first_dark in 0..=allowed {
            let mut edited = fixture(f);
            for (i, &r) in regions.iter().enumerate() {
                paint(
                    &mut edited,
                    r,
                    if i < first_dark { [255; 3] } else { [40; 3] },
                );
            }
            assert!(edited.refresh_gray());
            assert!(
                cache.detect(id, &edited).is_some(),
                "fixture destroyed {id}"
            );
            let a = observe(&mut AutomationEngine::new(), &c, &edited, cache, now)?;
            if first_dark == allowed {
                assert_eq!(
                    a, None,
                    "client{n}: no safe zone; do not click another UI element"
                );
            } else {
                let close =
                    a.ok_or_else(|| problem(format!("client{n}: dark zone {first_dark} ignored")))?;
                assert_eq!(
                    (close.id, close.kind, close.bounds),
                    (id, ActionKind::ClickBackdrop, regions[first_dark])
                );
            }
        }
    }
    Ok(())
}

fn panel_flows(corpus: &mut Corpus) -> Result<()> {
    for n in [1, 14, 15, 16, 25, 26] {
        Flow::new(corpus).backdrop(n, 0)?;
    }
    let mut camera = Flow::new(corpus);
    camera.c.features.auto_random_events = true;
    camera.idle(28, 0)?;
    camera.c.random_events.camera_mission = true;
    camera.idle(5, 500)?;
    camera.idle(7, 1000)?;
    camera.click(28, 2000, "camera_mission")?;
    camera.click(24, 3400, "camera_shutter")?;
    camera.idle(24, 5000)?; // no second shutter click during the transition
    camera.backdrop(25, 6100)?;
    camera.backdrop(26, 8500)?;

    let mut daily = Flow::new(corpus);
    daily.c.features.auto_daily_tasks = true;
    daily.c.tasks.daily_mission = true;
    daily.c.tasks.achievement = true;
    daily.click(2, 0, "daily_mission")?;
    daily.click(20, 1100, "task_claim")?;
    daily.click(20, 2600, "task_claim")?;
    daily.click(21, 4600, "achievement_tab")?;
    daily.click(22, 6300, "task_claim")?;
    daily.backdrop(23, 8100)?;
    daily.c.tasks.achievement = false;
    daily.backdrop(21, 10500)?;

    let mut recipe = Flow::new(corpus);
    recipe.idle(2, 0)?;
    recipe.c.features.auto_recipe_upgrade = true;
    recipe.click(2, 2000, "recipe_book")?;
    recipe.c.upgrade.long_press_min_ms = 250;
    recipe.target(18, 3500, "recipe_upgrade_btn", ActionKind::HoldUntilGone)?;
    recipe.backdrop(19, 4000)?; // First grey observation; no second upgrade or close timer.
    let mut mail = Flow::new(corpus);
    mail.c.features.auto_daily_tasks = true;
    mail.idle(28, 0)?;
    mail.c.tasks.mail_or_gift = true;
    mail.reject(28, 999, "mail_banner")?; // should not consume the HUD cooldown
    mail.click(28, 1000, "mail_banner")?;
    mail.reject(17, 2499, "mail_claim_all")?;
    mail.click(17, 2500, "mail_claim_all")?;
    mail.idle(17, 3999)?;
    mail.click(17, 4000, "mail_claim_all")?;
    mail.idle(17, 5499)?;
    mail.click(17, 5500, "mail_claim_all")?;
    mail.reject(17, 7099, "mail_marker")?;
    mail.backdrop(17, 7100)?; // still-visible button: exactly three successful attempts
    Ok(())
}

#[derive(Clone, Copy)]
enum Event {
    Frog,
    Butterfly,
    Snail,
    Jar,
    Offline,
}
impl Event {
    fn enable(self, c: &mut AppConfig, enabled: bool) {
        match self {
            Self::Frog => c.random_events.frog_prince = enabled,
            Self::Butterfly => c.random_events.butterfly = enabled,
            Self::Snail => c.random_events.event_snail = enabled,
            Self::Jar => c.random_events.jar_fairy = enabled,
            Self::Offline => c.random_events.offline_reward = enabled,
        }
    }
}
fn reward_flows(corpus: &mut Corpus) -> Result<()> {
    for (event, n) in [
        (Event::Frog, 8),
        (Event::Butterfly, 10),
        (Event::Offline, 11),
        (Event::Jar, 12),
        (Event::Snail, 29),
    ] {
        for (pass, on) in [(false, true), (true, false), (true, true)] {
            let mut run = Flow::new(corpus);
            run.c.features.auto_random_events = true;
            run.c.privileges.ad_free_pass = pass;
            // An unrelated enabled reward must not authorize this modal. Keep the
            // HUD-only jar case isolated; other HUD actions would be legitimate there.
            if !on && n != 12 {
                run.c.random_events.butterfly = true;
                run.c.random_events.frog_prince = true;
            }
            event.enable(&mut run.c, on);
            if pass && on {
                let a = run.action(n, 0)?;
                assert_eq!(a.kind, ActionKind::Click);
                assert!(
                    a.id == "claim_reward" || (n == 12 && a.id == "jar_claim_reward"),
                    "client{n}: {a:?}"
                );
                let box_px = match n {
                    11 => (192, 612, 330, 674),
                    12 => (225, 641, 363, 698),
                    _ => (193, 546, 328, 609),
                };
                let r = a.bounds;
                assert!(
                    inside(box_px, r.x, r.y + TOP)
                        && inside(box_px, r.x + r.width - 1, r.y + r.height - 1 + TOP),
                    "client{n} action not wholly on green button: {r:?}"
                );
            } else if n == 12 {
                run.idle(n, 0)?;
            } else {
                run.backdrop(n, 0)?;
            }
        }
    }
    for (event, id, start, located, entity, popup) in [
        (Event::Frog, "frog_prince", 6, 7, "frog_entity", 8),
        (Event::Butterfly, "butterfly", 5, 28, "butterfly_entity", 10),
        (Event::Snail, "event_snail", 2, 28, "snail_entity", 29),
    ] {
        let mut run = Flow::new(corpus);
        run.c.features.auto_random_events = true;
        event.enable(&mut run.c, true);
        run.idle(start, 0)?;
        run.c.privileges.ad_free_pass = true;
        run.click(start, 1000, id)?;
        run.idle(located, 1899)?;
        let (f, cache) = run.corpus.select(located)?;
        let body = cache
            .detect(entity, f)
            .and_then(|r| cache.action_rect(entity, r))
            .ok_or_else(|| problem(format!("missing {entity} on client{located}")))?;
        let tap_ms = if matches!(event, Event::Frog) {
            run.idle(located, 1900)?;
            2150
        } else {
            1900
        };
        let a = run.action(located, tap_ms)?;
        assert_eq!(
            (a.kind, a.bounds),
            (ActionKind::Click, body),
            "{entity}: a fallback region is not a hit on the located entity"
        );
        // A bubble-inclusive recognition crop can have its center in empty grass.
        // The actual click target must instead center on the pictured creature.
        let body_pixels = match event {
            Event::Frog => (254, 504, 269, 525),
            Event::Snail => (243, 501, 281, 531),
            Event::Butterfly => (243, 429, 273, 442),
            Event::Offline | Event::Jar => return Err(problem("not a scene entity")),
        };
        let (x, y) = center(a.bounds);
        assert!(
            inside(body_pixels, x, y),
            "{entity} click center ({x},{y}) off creature"
        );
        assert!(
            inside(body_pixels, a.x, a.y + TOP),
            "{entity} tap on bubble/grass: {a:?}"
        );
        run.click(popup, tap_ms + 1, "claim_reward")?; // no waiting for entry cooldown or the next pan

        // A completed claim starts a fresh ordinary ten-second entry cooldown.
        run.idle(start, tap_ms + 10_000)?;
        run.click(start, tap_ms + 10_001, id)?;

        // Only the butterfly permits one HUD-validated fallback.
        let mut blind = Flow::new(run.corpus);
        blind.c.features.auto_random_events = true;
        event.enable(&mut blind.c, true);
        blind.c.privileges.ad_free_pass = true;
        blind.click(start, 0, id)?;
        let (frame, cache) = blind.corpus.select(start)?;
        assert!(cache.detect(entity, frame).is_none());
        if matches!(event, Event::Frog | Event::Snail) {
            blind.idle(start, 900)?;
        } else {
            let zone = percent_rect(frame, 46, 45, 8, 6);
            let a = blind.action(start, 900)?;
            assert_eq!(
                (a.id, a.kind, a.bounds),
                ("event_center", ActionKind::Click, zone)
            );
        }
        blind.idle(start, 1799)?;
        blind.c.features.auto_collect_dishes = true;
        blind.target(start, 1800, "collect_dishes", ActionKind::RapidTap)?;
        blind.c.features.auto_collect_dishes = false;
        for ms in [11_800, 46_799] {
            blind.idle(start, ms)?;
        }
        blind.click(start, 46_800, id)?;
    }
    // Reward observed during camera settling preempts the pending center tap;
    // revoking the pass between those frames must take effect immediately.
    let mut revoked = Flow::new(corpus);
    revoked.c.features.auto_random_events = true;
    revoked.c.random_events.frog_prince = true;
    revoked.c.privileges.ad_free_pass = true;
    revoked.click(7, 0, "frog_prince")?;
    revoked.c.privileges.ad_free_pass = false;
    revoked.backdrop(8, 300)?;
    let mut timeout = Flow::new(corpus);
    timeout.c.features.auto_random_events = true;
    timeout.c.random_events.frog_prince = true;
    timeout.c.privileges.ad_free_pass = true;
    timeout.click(7, 0, "frog_prince")?;
    timeout.c.features.auto_collect_dishes = true;
    // After prolonged loss of the event, resume normal HUD work, not a stale center tap.
    timeout.idle(13, 899)?;
    // No intermediate probes during this gap: at the exact TTL the frog is
    // cooled down, while unrelated sales are free to resume immediately.
    timeout.target(13, 10_000, "collect_dishes", ActionKind::RapidTap)?;
    timeout.c.features.auto_collect_dishes = false;
    timeout.idle(7, 54_999)?;
    timeout.click(7, 55_000, "frog_prince")?;
    Ok(())
}
#[test]
fn real_corpus_action_replays_never_send_input() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    panel_flows(&mut corpus)?;
    reward_flows(&mut corpus)?;
    let mut bubble = Flow::new(&mut corpus);
    bubble.c.features.auto_random_events = true;
    bubble.idle(5, 0)?;
    bubble.c.random_events.recipe_bubble = true;
    let a = bubble.click(5, 1000, "recipe_bubble")?;
    assert!(on_bubble(5, a.x, a.y + TOP));
    let mut upgrade = Flow::new(&mut corpus);
    upgrade.c.features.auto_upgrade = true;
    upgrade.target(2, 0, "upgrade", ActionKind::HoldUntilGone)?;
    upgrade.idle(13, 3000)?;
    upgrade.c.upgrade.mode = UpgradeMode::Click;
    upgrade.click(28, 6000, "upgrade")?;
    Ok(())
}

// Check the complete allowable receipt rectangle: the live executor accepts a
// slightly rounded cursor only inside these bounds. No OS receipt is fabricated.
fn assert_first_slot(a: Action, n: u8, f: &FrameBuffer, original: &FrameBuffer) -> Result<()> {
    assert_eq!((a.id, a.kind), ("collect_dishes", ActionKind::RapidTap));
    let core = match n {
        2 => (31, 926, 60, 953),       // discounted plate
        5 => (31, 925, 58, 954),       // bottle
        28 => (26, 932, 64, 957),      // plate
        HUD_540 => (32, 951, 62, 986), // bottle below the offline pile
        _ => return Err(problem("missing first-slot body annotation")),
    };
    let r = a
        .bounds
        .to_client(TOP, f.width, f.height + TOP)
        .ok_or_else(|| problem("dish input bounds escaped client"))?;
    assert!(r.contains(a.x, a.y + TOP));
    for (x, y) in [
        (r.x, r.y),
        (r.x + r.width - 1, r.y + r.height - 1),
        (a.x, a.y + TOP),
    ] {
        let (raw_x, raw_y) = original_point(x, y - TOP, f, original);
        assert!(
            inside(core, raw_x, raw_y),
            "{}: ({raw_x},{raw_y}) outside first dish {core:?}: {r:?}",
            filename(n)
        );
    }
    Ok(())
}

#[test]
fn rapid_sale_dispatches_only_inside_first_dish_even_for_a_far_right_price() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let mut c = isolated();
    c.features.auto_collect_dishes = true;
    for n in [2, 5, 28, HUD_540] {
        let Some(original) = corpus.frames.get(&n) else {
            continue;
        };
        for permille in SCALES {
            let f = scaled(original, permille)?;
            corpus.cache.prepare(f.width, f.height)?;
            let a = observe(
                &mut AutomationEngine::new(),
                &c,
                &f,
                &corpus.cache,
                Instant::now(),
            )?
            .ok_or_else(|| problem(format!("{} @ {permille}: missing rapid sale", filename(n))))?;
            assert_first_slot(a, n, &f, original)?;
        }
    }
    let (f, cache) = corpus.select(5)?;
    let mut right = fixture(f);
    paint(
        &mut right,
        Rect {
            x: 0,
            y: f.height - 18,
            width: 448, // client5: the eighth price coin spans x≈453..466.
            height: 18,
        },
        [183, 148, 130],
    );
    assert!(right.refresh_gray());
    let coin = cache
        .detect("collect_dishes", &right)
        .ok_or_else(|| problem("expected price in rightmost slot"))?;
    assert!(inside(
        (451, 964, 468, 981),
        coin.x + coin.width / 2,
        TOP + coin.y + coin.height / 2
    ));
    let mut engine = AutomationEngine::new();
    let now = Instant::now();
    let a = observe(&mut engine, &c, &right, cache, now)?
        .ok_or_else(|| problem("missing rightmost price dispatch"))?;
    assert_first_slot(a, 5, &right, f)?;
    paint(
        &mut right,
        Rect {
            x: 0,
            y: f.height - 18,
            width: f.width,
            height: 18,
        },
        [183, 148, 130],
    );
    assert!(right.refresh_gray());
    assert!(observe(&mut engine, &c, &right, cache, now + Duration::from_secs(2))?.is_none());
    Ok(())
}

#[test]
fn ferret_treasure_collects_directly_without_entitlement_at_all_scales() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    for &(n, _) in ROUND_SIXTEEN {
        let Some(original) = corpus.frames.get(&n) else {
            continue;
        };
        for scale in SCALES {
            let frame = scaled(original, scale)?;
            corpus.cache.prepare(frame.width, frame.height)?;
            let mut cfg = isolated();
            cfg.privileges.ad_free_pass = false;
            cfg.features.auto_collect_dishes = true;
            let now = Instant::now();
            for enabled in [true, false] {
                cfg.features.auto_random_events = enabled;
                let mut engine = AutomationEngine::new();
                if enabled {
                    let a = observe(&mut engine, &cfg, &frame, &corpus.cache, now)?.ok_or_else(
                        || problem(format!("client{n} @ {scale}: missing treasure click")),
                    )?;
                    assert_eq!((a.id, a.kind), ("ferret_treasure", ActionKind::Click));
                    let (x, y) = original_point(a.x, a.y, &frame, original);
                    assert!(inside(FERRET_FACE, x, y), "client{n} @ {scale}: ({x},{y})");
                }
                // During the chest cooldown the next frame can sell immediately.
                // A disabled chest must also let the sale run on the very first frame.
                let next = observe(
                    &mut engine,
                    &cfg,
                    &frame,
                    &corpus.cache,
                    now + Duration::from_millis(1),
                )?;
                assert_eq!(
                    next.map(|a| a.id),
                    Some("collect_dishes"),
                    "client{n} @ {scale}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn real_offline_pile_preempts_hud_waits_for_modal_and_checks_each_permission() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    for n in [2, HUD_540] {
        if !corpus.frames.contains_key(&n) {
            continue;
        }
        let mut run = Flow::new(&mut corpus);
        run.c = AppConfig::default();
        run.c.privileges.ad_free_pass = true;
        run.c.features.auto_random_events = true;
        run.c.random_events.offline_reward = true;
        run.c.random_events.butterfly = true;
        run.c.random_events.event_snail = true;
        run.click(n, 0, "offline_reward_entry")?;
        run.idle(n, 120)?; // already tapped; let the panel animate instead of selling or upgrading
        run.click(11, 800, "claim_reward")?;
        for (pass, master, offline) in [
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            let mut gated = Flow::new(&mut corpus);
            gated.c.privileges.ad_free_pass = pass;
            gated.c.features.auto_random_events = master;
            gated.c.random_events.offline_reward = offline;
            gated.c.features.auto_collect_dishes = true;
            gated.target(n, 0, "collect_dishes", ActionKind::RapidTap)?;
            gated.backdrop(11, 800)?;
        }
    }
    Ok(())
}

#[test]
fn jar_entry_preempts_sidebar_waits_through_flashes_and_claims_only_after_emergence() -> Result<()>
{
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    if !corpus.frames.contains_key(&FIRST_JAR_FLASH) {
        return Ok(());
    }
    let mut run = Flow::new(&mut corpus);
    run.c.features.auto_random_events = true;
    run.c.privileges.ad_free_pass = true;
    run.c.random_events.jar_fairy = true;
    run.c.random_events.butterfly = true;
    run.c.features.auto_collect_dishes = true;
    run.c.features.auto_daily_tasks = true;
    run.c.tasks.daily_mission = true;
    run.click(FIRST_JAR_FLASH, 0, "jar_fairy_entry")?;
    run.engine = AutomationEngine::new();
    run.click(5, 0, "butterfly")?;
    run.click(FIRST_JAR_FLASH, 1000, "jar_fairy_entry")?;
    // Four subsequent frames from the same 255ms burst. Never re-tap the jar,
    // continue the butterfly's central follow-up, or sell while the cat emerges.
    for (n, ms) in [(47, 1080), (48, 1134), (49, 1206), (50, 1255), (50, 3400)] {
        run.idle(n, ms)?;
    }
    run.c.features.auto_collect_dishes = false;
    run.c.features.auto_daily_tasks = false;
    let a = run.action(12, 3450)?;
    assert_eq!(a.kind, ActionKind::Click);
    assert!(matches!(a.id, "claim_reward" | "jar_claim_reward"));
    assert!(inside((225, 641, 363, 698), a.x, a.y + TOP));
    run.idle(12, 3500)?;

    // Start directly on the emerged cat, with NO preceding entry cooldown. A
    // lingering jar and a cooling reward must not dispatch another summon.
    let mut emerged = Flow::new(&mut corpus);
    emerged.c.features.auto_random_events = true;
    emerged.c.privileges.ad_free_pass = true;
    emerged.c.random_events.jar_fairy = true;
    let a = emerged.action(12, 0)?;
    assert!(matches!(a.id, "claim_reward" | "jar_claim_reward"));
    emerged.idle(12, 500)?;
    for (pass, master, jar) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        let mut gated = Flow::new(&mut corpus);
        gated.c.features.auto_random_events = master;
        gated.c.privileges.ad_free_pass = pass;
        gated.c.random_events.jar_fairy = jar;
        gated.idle(FIRST_JAR_FLASH, 0)?;
        gated.idle(12, 1000)?;
    }
    Ok(())
}

#[test]
fn jar_summon_waits_for_its_title_and_yields_to_offline_pile() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let mut run = Flow::new(&mut corpus);
    run.c.features.auto_random_events = true;
    run.c.privileges.ad_free_pass = true;
    run.c.random_events.jar_fairy = true;
    run.c.random_events.offline_reward = true;
    run.c.features.auto_collect_dishes = true;
    run.click(3, 0, "jar_fairy_entry")?;
    let (blue_cat, cache) = run.corpus.select(12)?;
    let mut no_title = fixture(blue_cat);
    paint(
        &mut no_title,
        Rect {
            x: 184,
            y: 547,
            width: 216,
            height: 43,
        },
        [128; 3],
    );
    assert!(no_title.refresh_gray());
    assert!(cache.detect("jar_reward_marker", &no_title).is_none());
    for id in [
        "jar_fairy",
        "claim_reward",
        "jar_claim_reward",
        "collect_dishes",
    ] {
        assert!(cache.detect(id, &no_title).is_some(), "fixture lost {id}");
    }
    assert_eq!(
        observe(
            &mut run.engine,
            &run.c,
            &no_title,
            cache,
            run.origin + Duration::from_millis(200)
        )?,
        None,
        "jar title has not appeared; do not repeat the summon, press the reward, or sell dishes during the wait"
    );
    run.click(2, 400, "offline_reward_entry")?;
    run.idle(3, 500)?;
    run.click(11, 850, "claim_reward")?;
    Ok(())
}

#[test]
fn daily_page_switches_to_badged_tab_and_reopens_according_to_claim_result() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    if !corpus.frames.contains_key(&TASK_540) {
        return Ok(());
    }
    for claim_page in [None, Some(20), Some(22)] {
        let mut run = Flow::new(&mut corpus);
        run.c.features.auto_daily_tasks = true;
        run.c.tasks.daily_mission = true;
        run.c.tasks.achievement = true;
        run.click(FIRST_JAR_FLASH, 0, "daily_mission")?;
        if claim_page == Some(20) {
            run.click(20, 350, "task_claim")?;
        }
        run.click(TASK_540, 1200, "achievement_tab")?;
        if claim_page == Some(22) {
            run.click(22, 2300, "task_claim")?;
        }
        run.backdrop(23, 4000)?;
        let reopen = 4000 + if claim_page.is_some() { 10_000 } else { 60_000 };
        run.idle(FIRST_JAR_FLASH, reopen - 1)?;
        run.click(FIRST_JAR_FLASH, reopen, "daily_mission")?;
    }
    Ok(())
}

#[test]
fn real_drag_sequence_stays_manual_and_transitions_to_feeding() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    if !corpus.frames.contains_key(&DRAG_FIRST) {
        return Ok(());
    }
    for pass in [false, true] {
        let mut flow = Flow::new(&mut corpus);
        flow.c = AppConfig::default();
        flow.c.privileges.ad_free_pass = pass;
        flow.c.features.auto_random_events = true;
        flow.c.random_events.cat_play = false;
        flow.c.random_events.cat_feed = true;
        for n in DRAG_FIRST..FEED_START {
            flow.idle(n, u64::from(n - DRAG_FIRST) * 500)?;
        }
        flow.click(
            FEED_START,
            3000,
            if pass {
                "cat_feed_x2"
            } else {
                "cat_feed_normal"
            },
        )?;
        flow.idle(FEED_NEXT, 3100)?; // Same buttons still visible; don't collect twice in two frames.
        flow.idle(FEED_DONE, 5000)?; // Voucher toast above the hearts; no button remains.
    }
    Ok(())
}

// Real frames and the shipping detector all the way to the dispatch boundary. The
// only test double here is the OS input sink; a missing action is not a success.
#[test]
fn reported_live_pages_route_to_the_correct_control_at_each_scale() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    for &(n, name) in OPTIONAL {
        if n == RECIPE {
            continue; // Covered together with client18/19 in the recipe action replay.
        }
        let Some(original) = corpus.frames.get(&n) else {
            continue;
        };
        for permille in SCALES {
            let resized;
            let f = if permille == 1000 {
                original
            } else {
                resized = scaled(original, permille)?;
                &resized
            };
            corpus.cache.prepare(f.width, f.height)?;
            for (pass, event_on) in [(false, true), (true, true), (true, false)] {
                let mut c = AppConfig::default();
                c.privileges.ad_free_pass = pass;
                c.features.auto_random_events = true;
                c.features.auto_daily_tasks = true;
                c.tasks.mail_or_gift = true;
                c.random_events.cat_play = false;
                c.random_events.cat_feed = event_on;
                c.random_events.event_snail = event_on;
                c.random_events.butterfly = event_on;
                let mut engine = AutomationEngine::new();
                let start = Instant::now();
                let mut tick = |ms| {
                    observe(
                        &mut engine,
                        &c,
                        f,
                        &corpus.cache,
                        start + Duration::from_millis(ms),
                    )
                };
                let action = tick(0)?;
                let pct = f64::from(permille) / 10.;
                let ctx = format!("{name} @ {pct}% pass={pass} event_on={event_on}");
                if n == PLAY {
                    assert_eq!(action, None, "{ctx}: never touch a toy or its backdrop");
                    assert_eq!(tick(12_000)?, None, "{ctx}: still waiting for the user");
                    continue;
                }
                if n == FEED && !event_on {
                    assert_eq!(
                        action, None,
                        "{ctx}: disabled feeding must not click either choice"
                    );
                    continue;
                }
                let a = action.ok_or_else(|| problem(format!("{ctx}: no action")))?;
                if matches!(n, SNAIL | BUTTERFLY) && (!pass || !event_on) {
                    assert_eq!(
                        a.kind,
                        ActionKind::ClickBackdrop,
                        "{ctx}: reward without permission"
                    );
                    assert!(backdrops(f).contains(&a.bounds), "{ctx}: {a:?}");
                    continue;
                }
                let id = match n {
                    MAIL => "mail_claim_all",
                    FEED if pass => "cat_feed_x2",
                    FEED => "cat_feed_normal",
                    SNAIL | BUTTERFLY => "claim_reward",
                    _ => return Err(problem("unannotated optional live page")),
                };
                let l = LABELS
                    .iter()
                    .find(|l| l.id == id)
                    .ok_or_else(|| problem("missing action label"))?;
                let expected_area = area(n, l);
                let check = |a: Action| {
                    assert_eq!((a.kind, a.id), (ActionKind::Click, id), "{ctx}");
                    let (x, y) = original_point(a.x, a.y, f, original);
                    assert!(
                        inside(expected_area, x, y),
                        "{ctx}: tap ({x},{y}) outside {expected_area:?}"
                    );
                };
                check(a);
                if id == "claim_reward" {
                    for t in [1500, 3000] {
                        assert_eq!(tick(t - 1)?, None, "{ctx}: retried or dismissed too soon");
                        check(
                            tick(t)?.ok_or_else(|| problem(format!("{ctx}: no retry at {t}ms")))?,
                        );
                    }
                    assert!(
                        tick(4500)?.is_none_or(|a| a.kind == ActionKind::ClickBackdrop),
                        "{ctx}: fourth reward click"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn recipe_panel_dispatch_targets_the_button_core_never_the_grey_control() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let mut config = isolated();
    config.features.auto_recipe_upgrade = true;
    for n in [18, 19, RECIPE] {
        let Some(original) = corpus.frames.get(&n) else {
            continue;
        };
        for permille in SCALES {
            let resized;
            let f = if permille == 1000 {
                original
            } else {
                resized = scaled(original, permille)?;
                &resized
            };
            corpus.cache.prepare(f.width, f.height)?;
            let mut engine = AutomationEngine::new();
            let ctx = format!("{} @ {}%", filename(n), f64::from(permille) / 10.);
            let a = observe(&mut engine, &config, f, &corpus.cache, Instant::now())?
                .ok_or_else(|| problem(format!("{ctx}: recipe panel did not dispatch")))?;
            if n == 19 {
                assert!(
                    corpus.cache.detect("recipe_upgrade_btn", f).is_none(),
                    "{ctx}: grey control accepted"
                );
                assert_eq!(
                    a.kind,
                    ActionKind::ClickBackdrop,
                    "{ctx}: grey upgrade clicked"
                );
                continue;
            }
            assert_eq!(
                (a.kind, a.id),
                (ActionKind::HoldUntilGone, "recipe_upgrade_btn"),
                "{ctx}"
            );
            assert_eq!(
                a.hold_ms, None,
                "{ctx}: continuous hold has no fixed duration"
            );
            let r = a.bounds;
            assert!(r.width > 0 && r.height > 0, "{ctx}: empty action bounds");
            // State-machine actions are game pixels, NOT Windows client receipts.
            // Compare both corners and the actual sampled tap to the raw screenshot.
            for (x, y) in [
                (r.x, r.y),
                (r.x + r.width - 1, r.y + r.height - 1),
                (a.x, a.y),
            ] {
                let (raw_x, raw_y) = original_point(x, y, f, original);
                assert!(
                    inside(recipe_core(n), raw_x, raw_y),
                    "{ctx}: action {a:?} gives raw ({raw_x},{raw_y}) outside {:?}",
                    recipe_core(n)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn frog_pan_confirms_the_body_at_both_zoom_levels_and_the_map_edge() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let mut cfg = isolated();
    cfg.features.auto_random_events = true;
    cfg.random_events.frog_prince = true;
    cfg.privileges.ad_free_pass = true;
    for n in [7, 52, 53, 54, 55] {
        let Some(original) = corpus.frames.get(&n) else {
            continue;
        };
        let sidebar = if n == 7 { 6 } else { FROG_EDGE };
        let start = corpus
            .frames
            .get(&sidebar)
            .ok_or_else(|| problem("missing pre-pan HUD"))?;
        for scale in SCALES {
            let hud = scaled(start, scale)?;
            let f = scaled(original, scale)?;
            corpus.cache.prepare(f.width, f.height)?;
            let mut engine = AutomationEngine::new();
            let now = Instant::now();
            let opener = observe(&mut engine, &cfg, &hud, &corpus.cache, now)?;
            assert_eq!(
                opener.map(|a| (a.id, a.kind)),
                Some(("frog_prince", ActionKind::Click))
            );
            let tick = |ms| now + Duration::from_millis(ms);
            assert!(observe(&mut engine, &cfg, &f, &corpus.cache, tick(899))?.is_none());
            assert!(observe(&mut engine, &cfg, &f, &corpus.cache, tick(900))?.is_none());
            let a =
                observe(&mut engine, &cfg, &f, &corpus.cache, tick(1150))?.ok_or_else(|| {
                    problem(format!(
                        "{} @ {scale}‰: no frog body action after camera pan",
                        filename(n)
                    ))
                })?;
            assert_eq!((a.id, a.kind), ("frog_entity", ActionKind::Click));
            let expected = corpus
                .cache
                .detect("frog_entity", &f)
                .and_then(|r| corpus.cache.action_rect("frog_entity", r));
            assert_eq!(Some(a.bounds), expected);
            assert!(inside_safe_scene(&f, a.bounds) && a.bounds.contains(a.x, a.y));
            frog_click_pixels(n, a.bounds, &f, original)?;
        }
    }
    Ok(())
}

#[test]
fn reported_recipe_hold_closes_on_first_grey_frame_at_same_window_size() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let Some(ready) = corpus.frames.get(&RECIPE) else {
        return Ok(());
    };
    // The reported capture has no grey companion. Project the genuine exhausted
    // client19 panel to exactly the same canvas, keeping resize out of this transition.
    let grey = scaled(
        corpus
            .frames
            .get(&19)
            .ok_or_else(|| problem("missing grey recipe"))?,
        1025,
    )?;
    assert_eq!((ready.width, ready.height), (grey.width, grey.height));
    corpus.cache.prepare(ready.width, ready.height)?;
    assert!(corpus.cache.detect("recipe_marker", &grey).is_some());
    assert!(corpus.cache.detect("recipe_upgrade_btn", &grey).is_none());
    let mut c = isolated();
    c.features.auto_recipe_upgrade = true;
    c.upgrade.long_press_min_ms = 250;
    let start = Instant::now();
    let mut engine = AutomationEngine::new();
    let a = observe(&mut engine, &c, ready, &corpus.cache, start)?
        .ok_or_else(|| problem("reported live frame did not arm upgrade hold"))?;
    assert_eq!(
        (a.kind, a.id, a.hold_ms),
        (ActionKind::HoldUntilGone, "recipe_upgrade_btn", None)
    );
    let a = observe(
        &mut engine,
        &c,
        &grey,
        &corpus.cache,
        start + Duration::from_millis(500),
    )?
    .ok_or_else(|| problem("grey recipe waited for an extra panel cooldown"))?;
    assert_eq!((a.kind, a.id), (ActionKind::ClickBackdrop, "recipe_marker"));
    assert!(backdrops(&grey).contains(&a.bounds));

    c.upgrade.mode = UpgradeMode::Click;
    let a = observe(
        &mut AutomationEngine::new(),
        &c,
        ready,
        &corpus.cache,
        start,
    )?
    .ok_or_else(|| problem("click-mode recipe action missing"))?;
    assert_eq!(
        (a.kind, a.id, a.hold_ms),
        (ActionKind::Click, "recipe_upgrade_btn", None)
    );
    Ok(())
}

#[test]
fn jar_competes_with_the_live_balloon_and_preempts_pending_followup() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    for (pass, jar_enabled) in [(true, true), (false, true), (true, false)] {
        let mut run = Flow::new(&mut corpus);
        run.c.features.auto_random_events = true;
        run.c.privileges.ad_free_pass = pass;
        run.c.random_events.jar_fairy = jar_enabled;
        run.c.random_events.hot_air_balloon = true;
        if pass {
            run.c.random_events.event_snail = true;
            run.click(28, 0, "event_snail")?;
        }
        let a = run.action(12, 1000)?;
        if pass && jar_enabled {
            assert_eq!(a.kind, ActionKind::Click);
            assert!(matches!(a.id, "claim_reward" | "jar_claim_reward"));
            assert!(inside((225, 641, 363, 698), a.x, a.y + TOP));
        } else {
            assert_eq!(a.id, "hot_air_balloon");
            assert!(matches!(a.kind, ActionKind::Burst(3..=5)));
            assert!(inside((58, 55, 450, 361), a.x, a.y + TOP));
        }
        run.idle(13, 2500)?; // No stale event_center after the jar frame.
    }
    Ok(())
}

// Deliberately compose conflicting observations from equal-size real frames. Copy the
// actual recognized pixels and require both markers to survive the production matcher.
fn paste_detection(
    dst: &mut FrameBuffer,
    src: &FrameBuffer,
    cache: &TemplateCache,
    id: &str,
) -> Result<()> {
    assert_eq!((dst.width, dst.height), (src.width, src.height));
    let r = cache
        .detect(id, src)
        .ok_or_else(|| problem(format!("missing source {id}")))?;
    for y in r.y..r.y + r.height {
        let start = ((y * src.width + r.x) * 4) as usize;
        let end = start + r.width as usize * 4;
        dst.rgba[start..end].copy_from_slice(&src.rgba[start..end]);
    }
    assert!(dst.refresh_gray());
    Ok(())
}

#[test]
fn offline_reward_preempts_other_panels_but_respects_photo_safety() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let offline = corpus
        .frames
        .get(&11)
        .ok_or_else(|| problem("missing offline frame"))?;
    for (n, marker) in [
        (14, "store_marker"),
        (17, "mail_marker"),
        (25, "camera_preview"),
        (26, "share_success"),
        (29, "snail_reward_marker"),
    ] {
        let (panel, cache) = corpus.select(n)?;
        let mut frame = fixture(offline);
        paste_detection(&mut frame, panel, cache, marker)?;
        for id in [marker, "offline_reward_marker", "claim_reward"] {
            assert!(cache.detect(id, &frame).is_some(), "composite lacks {id}");
        }
        for pass in [true, false] {
            let mut run = Flow::new(&mut corpus);
            run.c.privileges.ad_free_pass = pass;
            run.c.features.auto_daily_tasks = true;
            run.c.tasks.mail_or_gift = true;
            run.c.features.auto_random_events = true;
            run.c.random_events.offline_reward = true;
            run.c.random_events.event_snail = true;
            if pass {
                run.click(28, 0, "event_snail")?;
            }
            let a = observe(
                &mut run.engine,
                &run.c,
                &frame,
                &run.corpus.cache,
                run.origin + Duration::from_secs(1),
            )?
            .ok_or_else(|| problem(format!("no action on offline + {marker}, pass={pass}")))?;
            if matches!(marker, "camera_preview" | "share_success") {
                assert_eq!((a.kind, a.id), (ActionKind::ClickBackdrop, marker));
                assert!(backdrops(&frame)[..2].contains(&a.bounds));
            } else if pass {
                assert_eq!((a.kind, a.id), (ActionKind::Click, "claim_reward"));
                assert!(inside((192, 612, 330, 674), a.x, a.y + TOP));
            } else {
                assert_eq!(
                    (a.kind, a.id),
                    (ActionKind::ClickBackdrop, "offline_reward_marker")
                );
                assert!(backdrops(&frame).contains(&a.bounds));
            }
            run.idle(13, 2500)?;
        }
    }
    Ok(())
}

#[test]
fn owner_waits_during_reward_button_fade_in() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let (f, cache) = corpus.select(8)?;
    let mut fade = fixture(f);
    // Remove the reward button only; keep the original frog panel and marker.
    paint(
        &mut fade,
        Rect {
            x: 193,
            y: 546 - TOP,
            width: 135,
            height: 63,
        },
        [232, 224, 207],
    );
    assert!(fade.refresh_gray());
    assert!(cache.detect("frog_reward_marker", &fade).is_some());
    assert!(cache.detect("claim_reward", &fade).is_none());
    let mut c = isolated();
    c.features.auto_random_events = true;
    c.random_events.frog_prince = true;
    c.privileges.ad_free_pass = true;
    let start = Instant::now();
    let mut engine = AutomationEngine::new();
    for ms in [0, 1499] {
        assert_eq!(
            observe(
                &mut engine,
                &c,
                &fade,
                cache,
                start + Duration::from_millis(ms)
            )?,
            None,
            "premature dismissal at {ms} ms"
        );
    }
    let a = observe(
        &mut engine,
        &c,
        f,
        cache,
        start + Duration::from_millis(1500),
    )?
    .ok_or_else(|| problem("missed the button after fade-in"))?;
    assert_eq!((a.kind, a.id), (ActionKind::Click, "claim_reward"));
    Ok(())
}

#[test]
fn private_corpus_is_not_required_in_a_clean_checkout() -> Result<()> {
    let checkout = tempfile::tempdir()?;
    assert!(load_frames(checkout.path())?.is_none());
    Ok(())
}

#[test]
fn manual_play_transitions_to_safe_feeding_without_reset() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let (Some(play), Some(feed)) = (corpus.frames.get(&PLAY), corpus.frames.get(&FEED)) else {
        return Ok(());
    };
    corpus.cache.prepare(feed.width, feed.height)?;
    let mut c = AppConfig::default();
    c.features.auto_random_events = true;
    c.random_events.cat_play = false;
    c.random_events.cat_feed = true;
    for pass in [false, true] {
        c.privileges.ad_free_pass = pass;
        let mut engine = AutomationEngine::new();
        let start = Instant::now();
        assert_eq!(observe(&mut engine, &c, play, &corpus.cache, start)?, None);
        let a = observe(
            &mut engine,
            &c,
            feed,
            &corpus.cache,
            start + Duration::from_secs(2),
        )?
        .ok_or_else(|| problem("feed page not acquired after manual play"))?;
        assert_eq!(
            (a.kind, a.id),
            (
                ActionKind::Click,
                if pass {
                    "cat_feed_x2"
                } else {
                    "cat_feed_normal"
                }
            )
        );
    }
    Ok(())
}

#[test]
fn invite_and_gift_modal_replays() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    if !corpus.frames.contains_key(&60) {
        return Ok(());
    }
    let mut invite = Flow::new(&mut corpus);
    invite.backdrop(57, 0)?;
    invite.c.features.auto_popup_recovery = false;
    invite.idle(57, 2000)?;
    for pass in [false, true] {
        let mut flow = Flow::new(&mut corpus);
        flow.c.features.auto_random_events = true;
        flow.c.random_events.cat_gift = true;
        flow.c.privileges.ad_free_pass = pass;
        let entry = flow.action(60, 0)?;
        assert_eq!(entry.id, "cat_gift_entry");
        assert!(inside((478, 545, 517, 585), entry.x, entry.y + TOP));
        flow.idle(61, 500)?;
        flow.idle(61, 3900)?;
        let choice = flow.click(62, 3950, "cat_gift_box")?;
        assert!(inside((248, 592, 291, 646), choice.x, choice.y + TOP));
        if pass {
            flow.click(63, 4400, "cat_gift_claim_all")?;
            flow.idle(64, 4600)?;
            flow.idle(64, 6399)?;
            flow.backdrop(64, 6400)?;
        } else {
            flow.backdrop(63, 4400)?;
        }
    }
    let mut stuck = Flow::new(&mut corpus);
    stuck.c.features.auto_random_events = true;
    stuck.c.random_events.cat_gift = true;
    stuck.c.privileges.ad_free_pass = true;
    for ms in [0, 1500, 3000] {
        stuck.click(63, ms, "cat_gift_claim_all")?;
    }
    stuck.backdrop(63, 4500)?;
    // The success text fades on the same fixed card, or the game dismisses it.
    for next in [61, 60] {
        let mut done = Flow::new(&mut corpus);
        done.idle(64, 0)?;
        done.idle(next, 1400)?;
        if next == 61 {
            done.backdrop(next, 1800)?;
        } else {
            done.idle(next, 1800)?;
        }
    }
    Ok(())
}

#[test]
fn ball_entry_select_drag_and_feed_replay() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    if ![PLAY, FEED, 60, 65]
        .iter()
        .all(|id| corpus.frames.contains_key(id))
    {
        return Ok(());
    }
    for pass in [false, true] {
        let mut f = Flow::new(&mut corpus);
        f.c.features.auto_random_events = true;
        f.c.random_events.cat_play = true;
        f.c.random_events.cat_feed = true;
        f.c.privileges.ad_free_pass = pass;
        f.click(60, 0, "cat_play_entry")?;
        let toy = f.click(PLAY, 400, "cat_play_toy")?;
        assert!(inside((245, 612, 295, 655), toy.x, toy.y + TOP));
        let drag = f.action(65, 800)?;
        assert_eq!(
            drag.kind,
            ActionKind::DragOscillate {
                axis: Axis::Horizontal
            }
        );
        assert!(inside((233, 436, 295, 497), drag.x, drag.y + TOP));
        assert!(
            drag.bounds.x >= 96
                && drag.bounds.x + drag.bounds.width <= 444
                && drag.bounds.y + TOP >= 324
                && drag.bounds.y + TOP + drag.bounds.height <= 675
        );
        f.click(
            FEED,
            2200,
            if pass {
                "cat_feed_x2"
            } else {
                "cat_feed_normal"
            },
        )?;
        f.engine.reset_context();
        f.c.random_events.cat_play = false;
        f.idle(60, 20000)?;
        f.idle(PLAY, 20100)?;
        f.idle(65, 20200)?;
    }
    Ok(())
}

#[test]
fn emerged_jar_claims_once_at_all_five_scales() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let Some(original) = corpus.frames.get(&56) else {
        return Ok(());
    };
    let mut cfg = isolated();
    cfg.features.auto_random_events = true;
    cfg.random_events.jar_fairy = true;
    cfg.privileges.ad_free_pass = true;
    for scale in SCALES {
        let f = scaled(original, scale)?;
        corpus.cache.prepare(f.width, f.height)?;
        let mut engine = AutomationEngine::new();
        let now = Instant::now();
        let a = observe(&mut engine, &cfg, &f, &corpus.cache, now)?
            .ok_or_else(|| problem("jar did not claim"))?;
        assert_eq!((a.id, a.kind), ("jar_claim_reward", ActionKind::Click));
        assert!(
            observe(
                &mut engine,
                &cfg,
                &f,
                &corpus.cache,
                now + Duration::from_millis(500)
            )?
            .is_none()
        );
    }
    Ok(())
}

// Original-client centers of the inner shutter circles. The sampled click and
// every possible corner of its box must fit within 14 px of these centers.
fn in_shutter_core(n: u8, x: u32, y: u32) -> bool {
    let (cx, cy) = if matches!(n, SHUTTER_542 | BARE_SHUTTER) {
        (271, 821)
    } else {
        (262, 800)
    };
    x.abs_diff(cx).pow(2) + y.abs_diff(cy).pow(2) <= 14 * 14
}

// Simulate a template miss with deterministic text only in the specified OCR region.
struct CoinOcr(autoladle::vision::ocr::Title, &'static str);
impl VisionDetector for CoinOcr {
    fn detect(&mut self, _: &FrameBuffer, _: &'static str) -> Result<Option<Detection>> {
        Ok(None)
    }
    fn recognize_text(&mut self, frame: &FrameBuffer, roi: Rect) -> Result<Option<String>> {
        Ok((roi == self.0.region(frame)).then(|| self.1.to_owned()))
    }
}

#[test]
fn coin_box_open_then_dismiss_at_all_scales() -> Result<()> {
    use autoladle::{
        platform::ocr::WindowsOcr,
        vision::ocr::{TextRecognizer, Title},
    };
    struct MissedTitle<'a> {
        templates: RealDetector<'a>,
        ocr: &'a mut WindowsOcr,
    }
    impl VisionDetector for MissedTitle<'_> {
        fn detect(&mut self, frame: &FrameBuffer, id: &'static str) -> Result<Option<Detection>> {
            if id == "coin_box_title" {
                return Ok(None);
            }
            self.templates.detect(frame, id)
        }
        fn recognize_text(&mut self, frame: &FrameBuffer, roi: Rect) -> Result<Option<String>> {
            if self.ocr.is_available() {
                return self.ocr.recognize_region(frame, roi);
            }
            CoinOcr(Title::CoinBox, "出现金币箱子！").recognize_text(frame, roi)
        }
    }
    let mut reader = WindowsOcr::try_chinese();
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let (Some(unopened), Some(result)) = (
        corpus.frames.get(&COIN_BOX),
        corpus.frames.get(&COIN_RESULT),
    ) else {
        return Ok(());
    };
    for scale in SCALES {
        let first = scaled(unopened, scale)?;
        let second = scaled(result, scale)?;
        for use_ocr in [false, true] {
            let mut cfg = isolated();
            cfg.features.auto_random_events = true;
            cfg.features.auto_popup_recovery = false;
            cfg.privileges.ad_free_pass = false;
            let mut engine = AutomationEngine::new();
            let now = Instant::now();
            corpus.cache.prepare(first.width, first.height)?;
            let open = observe(&mut engine, &cfg, &first, &corpus.cache, now)?
                .ok_or_else(|| problem("missing coin button click"))?;
            assert_eq!((open.id, open.kind), ("coin_box_marker", ActionKind::Click));
            let (cx, cy) = original_point(open.x, open.y, &first, unopened);
            assert!(cx.abs_diff(272).pow(2) + cy.abs_diff(604).pow(2) < 14 * 14);
            corpus.cache.prepare(second.width, second.height)?;
            let mut ocr = MissedTitle {
                templates: RealDetector(&corpus.cache),
                ocr: &mut reader,
            };
            let mut detector = RealDetector(&corpus.cache);
            let detector: &mut dyn VisionDetector = if use_ocr { &mut ocr } else { &mut detector };
            for (ms, random, recovery, closes) in [
                (1, true, false, true),
                (2, true, false, false),
                (3000, false, false, false),
                (4000, false, true, true),
                (8000, false, true, true),
                (12000, true, true, false),
            ] {
                cfg.features.auto_random_events = random;
                cfg.features.auto_popup_recovery = recovery;
                let mut sink = Recorder::default();
                let action = engine.step(
                    &cfg,
                    &second,
                    detector,
                    &mut sink,
                    now + Duration::from_millis(ms),
                )?;
                assert_eq!(sink.0, action);
                assert_eq!(
                    action.is_some(),
                    closes,
                    "scale={scale} OCR={use_ocr} t={ms}"
                );
                if let Some(a) = action {
                    assert_eq!(
                        (a.id, a.kind),
                        ("coin_box_title", ActionKind::ClickBackdrop)
                    );
                    assert!(backdrops(&second).contains(&a.bounds) && a.bounds.contains(a.x, a.y));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn aquarium_snail_dispatch_at_all_scales() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let Some(original) = corpus.frames.get(&AQUARIUM_SNAIL) else {
        return Ok(());
    };
    let mut cfg = isolated();
    cfg.features.auto_random_events = true;
    cfg.privileges.ad_free_pass = true;
    cfg.random_events.event_snail = true;
    for scale in SCALES {
        let frame = scaled(original, scale)?;
        corpus.cache.prepare(frame.width, frame.height)?;
        let a = observe(
            &mut AutomationEngine::new(),
            &cfg,
            &frame,
            &corpus.cache,
            Instant::now(),
        )?
        .ok_or_else(|| problem("missing aquarium snail"))?;
        assert_eq!((a.id, a.kind), ("event_snail", ActionKind::Click));
        let (x, y) = original_point(a.x, a.y, &frame, original);
        assert!(inside((24, 367, 63, 403), x, y));
    }
    Ok(())
}

#[test]
fn coin_box_local_ocr_requires_gold_and_shade() -> Result<()> {
    use autoladle::vision::ocr::Title;
    let Some(corpus) = Corpus::open()? else {
        return Ok(());
    };
    let Some(frame) = corpus.frames.get(&COIN_BOX) else {
        return Ok(());
    };
    let mut cfg = isolated();
    cfg.features.auto_random_events = true;
    let mut run = AutomationEngine::new();
    let mut reader = CoinOcr(Title::CoinInstruction, "请点击金币按钮！");
    let mut sink = Recorder::default();
    let now = Instant::now();
    let a = run
        .step(&cfg, frame, &mut reader, &mut sink, now)?
        .ok_or_else(|| problem("missing local OCR coin click"))?;
    assert_eq!(a.id, "coin_box_marker");
    assert!(a.bounds.contains(272, 604 - TOP));
    for (r, color) in [
        (percent_rect(frame, 3, 4, 4, 2), [255; 3]),
        (percent_rect(frame, 49, 57, 2, 1), [0; 3]),
    ] {
        let mut changed = fixture(frame);
        paint(&mut changed, r, color);
        assert!(changed.refresh_gray());
        assert!(
            AutomationEngine::new()
                .step(&cfg, &changed, &mut reader, &mut Recorder::default(), now)?
                .is_none()
        );
    }
    Ok(())
}

#[test]
fn coin_box_and_balloon_hud_dispatch_at_all_scales() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    for scale in SCALES {
        for n in [COIN_BOX, BALLOON_HUD] {
            let Some(original) = corpus.frames.get(&n) else {
                continue;
            };
            let frame = scaled(original, scale)?;
            corpus.cache.prepare(frame.width, frame.height)?;
            let now = Instant::now();
            let mut cfg = isolated();
            let mut engine = AutomationEngine::new();
            if n == COIN_BOX {
                cfg.features.auto_popup_recovery = true;
                assert_eq!(
                    observe(&mut engine, &cfg, &frame, &corpus.cache, now)?,
                    None
                );
                cfg.features.auto_random_events = true;
                cfg.privileges.ad_free_pass = false;
                let a = observe(&mut engine, &cfg, &frame, &corpus.cache, now)?
                    .ok_or_else(|| problem("missing gold paw"))?;
                assert_eq!((a.id, a.kind), ("coin_box_marker", ActionKind::Click));
                let r = a.bounds;
                for x in [r.x, r.x + r.width - 1] {
                    for y in [r.y, r.y + r.height - 1] {
                        let (cx, cy) = original_point(x, y, &frame, original);
                        assert!(cx.abs_diff(272).pow(2) + cy.abs_diff(604).pow(2) < 14 * 14);
                    }
                }
            } else {
                cfg.features.auto_random_events = true;
                cfg.privileges.ad_free_pass = true;
                cfg.random_events.recipe_bubble = true;
                for (balloon, snail, id) in [
                    (true, true, "hot_air_balloon"),
                    (false, true, "event_snail"),
                    (false, false, "recipe_bubble"),
                ] {
                    cfg.random_events.hot_air_balloon = balloon;
                    cfg.random_events.event_snail = snail;
                    let action = observe(
                        &mut AutomationEngine::new(),
                        &cfg,
                        &frame,
                        &corpus.cache,
                        now,
                    )?;
                    assert_eq!(action.map(|a| a.id), Some(id));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn opaque_camera_bubble_dispatches_inside_shutter_at_all_scales() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let mut cfg = isolated();
    cfg.features.auto_random_events = true;
    cfg.random_events.camera_mission = true;
    for n in [24, SHUTTER_542, BARE_SHUTTER] {
        let Some(original) = corpus.frames.get(&n) else {
            continue;
        };
        for scale in SCALES {
            let frame = scaled(original, scale)?;
            corpus.cache.prepare(frame.width, frame.height)?;
            let (raw, score) = corpus
                .cache
                .detect_scored("camera_shutter", &frame)
                .ok_or_else(|| problem(format!("{} @ {scale}: no camera bubble", filename(n))))?;
            assert!(score >= 0.90);
            let a = observe(
                &mut AutomationEngine::new(),
                &cfg,
                &frame,
                &corpus.cache,
                Instant::now(),
            )?
            .ok_or_else(|| problem("missing shutter click"))?;
            assert_eq!((a.id, a.kind), ("camera_shutter", ActionKind::Click));
            let r = a.bounds;
            assert_eq!(Some(r), corpus.cache.action_rect(a.id, raw));
            for x in [r.x, r.x + r.width - 1] {
                for y in [r.y, r.y + r.height - 1] {
                    let (cx, cy) = original_point(x, y, &frame, original);
                    assert!(
                        in_shutter_core(n, cx, cy),
                        "{} @ {scale}: corner ({cx},{cy})",
                        filename(n)
                    );
                }
            }
            let (x, y) = original_point(a.x, a.y, &frame, original);
            assert!(in_shutter_core(n, x, y));
            println!(
                "{} @ {scale} permille: ZNCC {score:.5}, client click ({x},{y})",
                filename(n)
            );
        }
    }
    Ok(())
}

#[test]
fn travel_entry_requires_the_plane_even_with_both_decoys_present() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    for (n, plane) in [(60, (478, 427, 520, 464)), (67, (480, 538, 520, 574))] {
        let Some(original) = corpus.frames.get(&n) else {
            continue;
        };
        // Erase only the plane. Leave the left ring and the red car intact.
        let (l, t, r, b) = plane;
        let mut erased = fixture(original);
        paint(
            &mut erased,
            Rect {
                x: l,
                y: t - TOP,
                width: r - l,
                height: b - t,
            },
            [143, 186, 129],
        );
        assert!(erased.refresh_gray());
        for scale in SCALES {
            let frame = scaled(original, scale)?;
            corpus.cache.prepare(frame.width, frame.height)?;
            let hit = corpus
                .cache
                .detect("travel_entry", &frame)
                .and_then(|r| corpus.cache.action_rect("travel_entry", r))
                .ok_or_else(|| problem(format!("{} @ {scale}: missing plane", filename(n))))?;
            for (x, y) in [
                (hit.x, hit.y),
                (hit.x + hit.width - 1, hit.y + hit.height - 1),
            ] {
                let (cx, cy) = original_point(x, y, &frame, original);
                assert!(inside(plane, cx, cy));
            }
            assert!(
                corpus
                    .cache
                    .detect("travel_entry", &scaled(&erased, scale)?)
                    .is_none()
            );
        }
    }
    for n in [HUD_542, WECHAT_AUTH] {
        let Some(original) = corpus.frames.get(&n) else {
            continue;
        };
        for scale in SCALES {
            let frame = scaled(original, scale)?;
            corpus.cache.prepare(frame.width, frame.height)?;
            assert!(corpus.cache.detect("travel_entry", &frame).is_none());
        }
    }
    Ok(())
}

#[test]
fn wechat_auth_owns_the_frame_while_bottom_controls_still_match() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let Some(original) = corpus.frames.get(&WECHAT_AUTH) else {
        return Ok(());
    };
    let mut cfg = isolated();
    cfg.features.auto_upgrade = true;
    cfg.features.auto_collect_dishes = true;
    for scale in SCALES {
        let frame = scaled(original, scale)?;
        corpus.cache.prepare(frame.width, frame.height)?;
        for id in ["wechat_auth_popup_marker", "upgrade", "collect_dishes"] {
            assert!(corpus.cache.detect(id, &frame).is_some(), "{id} @ {scale}");
        }
        cfg.features.auto_popup_recovery = true;
        let a = observe(
            &mut AutomationEngine::new(),
            &cfg,
            &frame,
            &corpus.cache,
            Instant::now(),
        )?
        .ok_or_else(|| problem("missing authorization backdrop click"))?;
        assert_eq!(
            (a.id, a.kind),
            ("wechat_auth_popup_marker", ActionKind::ClickBackdrop)
        );
        assert!(backdrops(&frame).contains(&a.bounds));
        assert!(frame.gray[(a.y * frame.width + a.x) as usize] < 152);
        cfg.features.auto_popup_recovery = false;
        assert_eq!(
            observe(
                &mut AutomationEngine::new(),
                &cfg,
                &frame,
                &corpus.cache,
                Instant::now()
            )?,
            None
        );
    }
    Ok(())
}

// Earlier HUD / cat-play recording outside the general page-flow matrix.
// Only its first three frames show the snail icon. None contains a scene snail.
#[test]
fn snail_detections_on_older_hud_and_cat_play_recording() -> Result<()> {
    let dir = Path::new(ROOT).join("captures");
    let mut cache = stock_cache(Path::new(ROOT))?;
    for (file, icon) in [
        ("client-1796033158252984100.png", true),
        ("client-1796033161577179200.png", true),
        ("client-1796033164622445100.png", true),
        ("client-1796033319754485400.png", false),
        ("client-1796033322665184400.png", false),
        ("client-1796033323723441200.png", false),
        ("client-1796033324067272200.png", false),
        ("client-1796033324298164700.png", false),
        ("client-1796033324528874700.png", false),
        ("client-1796033324742085300.png", false),
        ("client-1796033324943171600.png", false),
        ("client-1796033325142916900.png", false),
        ("client-1796033325345126100.png", false),
        ("client-1796033326778427000.png", false),
        ("client-1796033327246122700.png", false),
    ] {
        let path = dir.join(file);
        if !path.try_exists()? {
            continue;
        }
        let img = image::open(path)?.into_rgba8();
        let mut original = FrameBuffer {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
            gray: Vec::new(),
        };
        assert!(original.refresh_gray());
        assert_eq!(original.strip_wechat_chrome(), TOP);
        for scale in SCALES {
            let frame = scaled(&original, scale)?;
            cache.prepare(frame.width, frame.height)?;
            assert_eq!(
                cache.detect("event_snail", &frame).is_some(),
                icon,
                "{file} @ {scale}"
            );
            assert!(
                cache.detect("snail_entity", &frame).is_none(),
                "{file} @ {scale}"
            );
        }
    }
    Ok(())
}

// Incident PNGs are already cropped to the game canvas. As with captures/,
// private recordings are optional in a clean checkout.
fn incident_frame(incident: &str, n: u32) -> Result<Option<FrameBuffer>> {
    recorded_frame(&format!("20261207-{incident}"), n)
}
fn recorded_frame(incident: &str, n: u32) -> Result<Option<FrameBuffer>> {
    let dir = Path::new(ROOT).join("diagnostics/incidents").join(incident);
    if !dir.try_exists()? {
        return Ok(None);
    }
    let im = image::open(dir.join(format!("frames/f{n:06}.png")))?.into_rgba8();
    let mut frame = FrameBuffer {
        width: im.width(),
        height: im.height(),
        rgba: im.into_raw(),
        gray: vec![],
    };
    assert!(frame.refresh_gray());
    Ok(Some(frame))
}

#[test]
fn dec13_recipe_retries_on_the_first_scan_after_close_backoff() -> Result<()> {
    let mut cache = stock_cache(Path::new(ROOT))?;
    let mut cfg = isolated();
    cfg.features.auto_recipe_upgrade = true;
    let mut engine = AutomationEngine::new();
    let now = Instant::now();
    // Scan times relative to f17, after the long press ended. f14..16 were
    // probes while holding the mouse, not separate input opportunities.
    for (incident, n, ms, close) in [
        ("185015-close-limit", 17, 0, true),
        ("185015-close-limit", 18, 1284, true),
        ("185015-close-limit", 19, 2568, true),
        ("185040-stall", 3, 7867, false),
        ("185040-stall", 11, 17_505, false),
        ("185040-stall", 12, 18_582, true),
    ] {
        let Some(f) = recorded_frame(&format!("20261213-{incident}"), n)? else {
            return Ok(());
        };
        cache.prepare(f.width, f.height)?;
        let action = observe(
            &mut engine,
            &cfg,
            &f,
            &cache,
            now + Duration::from_millis(ms),
        )?;
        assert_eq!(
            action.map(|a| (a.id, a.kind)),
            close.then_some(("recipe_marker", ActionKind::ClickBackdrop)),
            "{incident}/{n}"
        );
        if n == 19 {
            assert_eq!(engine.take_diagnostic_notices(), ["关闭重试上限"]);
        }
    }
    Ok(())
}

#[test]
fn dec13_kitty_waits_for_the_paw_to_stop_moving() -> Result<()> {
    let mut cache = stock_cache(Path::new(ROOT))?;
    let mut cfg = isolated();
    cfg.features.auto_daily_tasks = true;
    cfg.tasks.baby_kitty_home = true;
    for (incident, start, end) in [
        ("175640-input", 2, 3),
        ("175724-input", 18, 19),
        ("175647-platform", 2, 9),
    ] {
        let mut engine = AutomationEngine::new();
        let now = Instant::now();
        for n in start..=end {
            let Some(f) = recorded_frame(&format!("20261213-{incident}"), n)? else {
                break;
            };
            cache.prepare(f.width, f.height)?;
            if n > start {
                let (r, score) = cache
                    .detect_scored("baby_kitty_nest", &f)
                    .ok_or_else(|| problem(format!("lost nest {incident}/{n}")))?;
                println!("{incident}/{n} nest: {score:.4} {r:?}");
                if n >= start + 2 {
                    assert!(
                        r.x.abs_diff(241) <= 2
                            && r.y.abs_diff(440) <= 2
                            && inside_safe_scene(&f, r)
                    );
                }
            }
            // Stop dispatch after entering the nest: the rest of the recording
            // shows the untouched scene, not the menu a click would have opened.
            if n <= start + 3 {
                let at = now + Duration::from_secs(u64::from(n - start));
                let action = observe(&mut engine, &cfg, &f, &cache, at)?;
                let expected = match n - start {
                    0 => Some("baby_kitty_entry"),
                    3 => Some("baby_kitty_nest"),
                    _ => None,
                };
                assert_eq!(action.map(|a| a.id), expected, "{incident}/{n}");
                if let Some(a) = action.filter(|a| a.id == "baby_kitty_nest") {
                    assert!(inside((240, 438, 342, 505), a.x, a.y));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn dec13_rainy_frog_tracks_the_body_after_the_camera_moves() -> Result<()> {
    let mut cache = stock_cache(Path::new(ROOT))?;
    let mut cfg = isolated();
    cfg.features.auto_random_events = true;
    cfg.random_events.frog_prince = true;
    cfg.privileges.ad_free_pass = true;
    for (time, first, second) in [
        ("181338", (318, 481), (308, 717)),
        ("183338", (268, 476), (271, 618)),
        ("183425", (242, 503), (277, 475)),
    ] {
        let incident = format!("20261213-{time}-sidebar-backoff");
        let mut engine = AutomationEngine::new();
        let now = Instant::now();
        let Some(hud) = recorded_frame(&incident, 17)? else {
            continue;
        };
        cache.prepare(hud.width, hud.height)?;
        assert_eq!(
            observe(&mut engine, &cfg, &hud, &cache, now)?.map(|a| a.id),
            Some("frog_prince")
        );
        for (n, ms, (cx, cy)) in [(18, 1000, first), (19, 2300, second)] {
            let f = recorded_frame(&incident, n)?.ok_or_else(|| problem(&incident))?;
            let (raw, score) = cache
                .detect_scored("frog_entity", &f)
                .ok_or_else(|| problem(format!("lost frog {time}/{n}")))?;
            let body = cache
                .action_rect("frog_entity", raw)
                .ok_or_else(|| problem("no frog core"))?;
            println!("{time}/{n} frog: {score:.4} {body:?}");
            assert!(inside_safe_scene(&f, raw) && inside_safe_scene(&f, body));
            for y in body.y..body.y + body.height {
                for x in body.x..body.x + body.width {
                    let i = ((y * f.width + x) * 4) as usize;
                    assert!(
                        x.abs_diff(cx) <= 3 && y.abs_diff(cy) <= 3 && frog_skin(&f.rgba[i..i + 3]),
                        "{time}/{n} ({x},{y})"
                    );
                }
            }
            let at = now + Duration::from_millis(ms);
            assert!(observe(&mut engine, &cfg, &f, &cache, at)?.is_none());
            // 183425 was panning continuously. For the two tap sequences,
            // repeat each pose to represent a settled confirmation scan.
            if time != "183425" || n == 19 {
                let action = observe(
                    &mut engine,
                    &cfg,
                    &f,
                    &cache,
                    at + Duration::from_millis(250),
                )?;
                assert_eq!(
                    action.map(|a| (a.id, a.bounds)),
                    Some(("frog_entity", body)),
                    "{time}/{n}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn rainy_and_night_snail_bodies_and_sidebar_entry_during_camera_pan() -> Result<()> {
    let mut cache = stock_cache(Path::new(ROOT))?;
    // Interior of the foot and scarf in each of the three successive pan frames.
    for (time, first_frame, cores) in [
        ("165437", 17, [(325, 440), (276, 467), (274, 342)]),
        ("165742", 17, [(253, 457), (265, 471), (266, 471)]),
        ("165829", 17, [(268, 473), (267, 473), (268, 473)]),
        ("165919", 15, [(244, 435), (264, 468), (265, 469)]),
        ("170008", 17, [(265, 469), (267, 472), (268, 473)]),
    ] {
        for (i, (left, top)) in cores.into_iter().enumerate() {
            let Some(f) =
                incident_frame(&format!("{time}-sidebar-backoff"), first_frame + i as u32)?
            else {
                continue;
            };
            cache.prepare(f.width, f.height)?;
            let hit = cache
                .detect("snail_entity", &f)
                .and_then(|r| cache.action_rect("snail_entity", r))
                .ok_or_else(|| problem(format!("snail missing {time}/{i}")))?;
            assert!(
                hit.x >= left
                    && hit.y >= top
                    && hit.x + hit.width <= left + 22
                    && hit.y + hit.height <= top + 15,
                "{time}/{i}: {hit:?}"
            );
            if time == "165437" && i == 0 {
                let icon = cache
                    .detect("cat_gift_entry", &f)
                    .and_then(|r| cache.action_rect("cat_gift_entry", r))
                    .ok_or_else(|| problem("missing cat gift"))?;
                assert!(
                    icon.x >= 505
                        && icon.x + icon.width <= 535
                        && icon.y >= 550
                        && icon.y + icon.height <= 575
                );
            }
        }
    }
    for n in 15..=19 {
        if let Some(f) = incident_frame("164437-sidebar-backoff", n)? {
            cache.prepare(f.width, f.height)?;
            assert!(
                cache.detect("snail_entity", &f).is_none(),
                "unmoved camera frame {n}"
            );
        }
    }
    Ok(())
}

#[test]
fn masked_title_and_gift_keep_their_thresholds_on_incident_frames_at_five_scales() -> Result<()> {
    let mut cache = stock_cache(Path::new(ROOT))?;
    for (id, minimum, incident, n) in [
        ("jar_reward_marker", 0.90, "165102-reward-context", 19),
        ("cat_gift_entry", 0.88, "165437-sidebar-backoff", 17),
    ] {
        let threshold = cache
            .threshold(id)
            .ok_or_else(|| problem(format!("missing {id}")))?;
        assert!(threshold >= minimum, "{id}: {threshold}");
        let Some(original) = incident_frame(incident, n)? else {
            continue;
        };
        for scale in SCALES {
            let frame = scaled(&original, scale)?;
            cache.prepare(frame.width, frame.height)?;
            let (_, score) = cache
                .detect_scored(id, &frame)
                .ok_or_else(|| problem(format!("missing {id} @ {scale}")))?;
            if scale == 1000 {
                assert!(score >= threshold + 0.03, "{id}: {score} at {threshold}");
            }
        }
    }
    Ok(())
}

#[test]
fn highlighted_jar_reward_requires_its_title_on_the_claim_frame() -> Result<()> {
    let Some(mut f) = incident_frame("165102-reward-context", 19)? else {
        return Ok(());
    };
    let mut cache = stock_cache(Path::new(ROOT))?;
    cache.prepare(f.width, f.height)?;
    let title = cache
        .detect("jar_reward_marker", &f)
        .ok_or_else(|| problem("missing jar owner"))?;
    let mut cfg = isolated();
    cfg.features.auto_random_events = true;
    cfg.privileges.ad_free_pass = true;
    cfg.random_events.jar_fairy = true;
    let now = Instant::now();
    let mut engine = AutomationEngine::new();
    assert_eq!(
        observe(&mut engine, &cfg, &f, &cache, now)?.map(|a| a.id),
        Some("jar_claim_reward")
    );
    paint(&mut f, title, [140; 3]);
    assert!(f.refresh_gray());
    assert!(cache.detect("jar_reward_marker", &f).is_none());
    assert!(cache.detect("jar_claim_reward", &f).is_some());
    assert!(observe(&mut engine, &cfg, &f, &cache, now + Duration::from_secs(60))?.is_none());
    Ok(())
}

#[test]
fn missed_santa_gift_settles_once_and_respects_the_ad_pass() -> Result<()> {
    let mut cache = stock_cache(Path::new(ROOT))?;
    let mut cfg = isolated();
    cfg.map_events.santa_hat = true;
    let now = Instant::now();
    let later = now + Duration::from_secs(3);
    for incident in [
        "20261218-200619-reward-context",
        "20261218-150523-reward-context",
    ] {
        let Some(original) = recorded_frame(incident, 19)? else {
            continue;
        };
        for scale in SCALES {
            let mut frame = scaled(&original, scale)?;
            cache.prepare(frame.width, frame.height)?;
            let title = cache.detect("santa_reward_marker", &frame).ok_or_else(|| {
                problem(format!("{incident} @ {scale}: missing consolation title"))
            })?;
            for pass in [true, false] {
                cfg.privileges.ad_free_pass = pass;
                let mut engine = AutomationEngine::new();
                let action = observe(&mut engine, &cfg, &frame, &cache, now)?.ok_or_else(|| {
                    problem(format!("{incident} @ {scale}: no action, pass={pass}"))
                })?;
                if pass {
                    assert_eq!(
                        (action.id, action.kind),
                        ("santa_reward_x2", ActionKind::Click)
                    );
                    let r = action.bounds;
                    for (x, y) in [(r.x, r.y), (r.x + r.width - 1, r.y + r.height - 1)] {
                        let (x, y) = original_point(x, y, &frame, &original);
                        assert!(
                            inside((216, 519, 336, 562), x, y - TOP),
                            "{incident} @ {scale}: {r:?}"
                        );
                    }
                } else {
                    assert_eq!(
                        (action.id, action.kind),
                        ("santa_reward_marker", ActionKind::ClickBackdrop)
                    );
                }
                assert!(observe(&mut engine, &cfg, &frame, &cache, later)?.is_none());
            }
            // Other reward cards can have both this token and the green button.
            paint(&mut frame, title, [140; 3]);
            assert!(frame.refresh_gray());
            assert!(cache.detect("santa_reward_marker", &frame).is_none());
            assert!(cache.detect("santa_reward_x2", &frame).is_some());
        }
    }
    Ok(())
}

#[test]
fn snow_map_santa_after_sidebar_pan_targets_the_body() -> Result<()> {
    let incident = "20261218-150420-sidebar-backoff";
    let Some(entry) = recorded_frame(incident, 16)? else {
        return Ok(());
    };
    let mut cache = stock_cache(Path::new(ROOT))?;
    let mut cfg = isolated();
    cfg.map_events.santa_hat = true;
    for (n, cx, cy) in [(18, 275, 443), (19, 275, 443), (17, 302, 411)] {
        let original =
            recorded_frame(incident, n)?.ok_or_else(|| problem("missing Santa frame"))?;
        for scale in SCALES {
            let mut engine = AutomationEngine::new();
            let now = Instant::now();
            let hud = scaled(&entry, scale)?;
            cache.prepare(hud.width, hud.height)?;
            assert!(cache.detect("santa_entity", &hud).is_none());
            assert_eq!(
                observe(&mut engine, &cfg, &hud, &cache, now)?.map(|a| a.id),
                Some("santa_entry"),
                "portrait @ {scale}"
            );
            let frame = scaled(&original, scale)?;
            let action = observe(
                &mut engine,
                &cfg,
                &frame,
                &cache,
                now + Duration::from_millis(999),
            )?
            .ok_or_else(|| problem(format!("missed Santa {n} @ {scale}")))?;
            assert_eq!(action.id, "santa_entity");
            let r = action.bounds;
            for (x, row) in [(r.x, r.y), (r.x + r.width - 1, r.y + r.height - 1)] {
                let (x, row) = original_point(x, row, &frame, &original);
                assert!(
                    inside((cx - 25, cy - 18, cx + 25, cy + 18), x, row - TOP),
                    "{n} @ {scale}: {r:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn snow_map_snail_after_sidebar_pan_lands_on_the_scarf_and_foot() -> Result<()> {
    let incident = "20261217-173501-sidebar-backoff";
    let Some(entry) = recorded_frame(incident, 17)? else {
        return Ok(());
    };
    let mut cache = stock_cache(Path::new(ROOT))?;
    let mut cfg = isolated();
    cfg.features.auto_random_events = true;
    cfg.random_events.event_snail = true;
    cfg.privileges.ad_free_pass = true;
    for (n, mirror) in [(18, false), (19, false), (19, true)] {
        let mut original =
            recorded_frame(incident, n)?.ok_or_else(|| problem("missing pan frame"))?;
        if mirror {
            // Reverse the creature without moving the HUD to the wrong side.
            for row in original
                .rgba
                .chunks_exact_mut(original.width as usize * 4)
                .skip(420)
                .take(70)
            {
                row.as_chunks_mut::<4>().0[220..322].reverse();
            }
        }
        for scale in SCALES {
            let mut engine = AutomationEngine::new();
            let now = Instant::now();
            let hud = scaled(&entry, scale)?;
            cache.prepare(hud.width, hud.height)?;
            assert_eq!(
                observe(&mut engine, &cfg, &hud, &cache, now)?.map(|a| a.id),
                Some("event_snail")
            );
            let frame = scaled(&original, scale)?;
            let action = observe(
                &mut engine,
                &cfg,
                &frame,
                &cache,
                now + Duration::from_millis(980),
            )?
            .ok_or_else(|| problem(format!("missed snow snail {n} @ {scale}, mirror={mirror}")))?;
            assert_eq!(action.id, "snail_entity");
            let r = action.bounds;
            for (x, y) in [(r.x, r.y), (r.x + r.width - 1, r.y + r.height - 1)] {
                let (x, y) = original_point(x, y, &frame, &original);
                let x = if mirror { original.width - 1 - x } else { x };
                assert!(
                    inside((262, 471, 282, 484), x, y - TOP),
                    "{n} @ {scale}: {r:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn mirrored_christmas_snails_keep_the_click_on_the_body() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    for (n, core) in [(XMAS_FAR, XMAS_FAR_CORE), (XMAS_MID, XMAS_MID_CORE)] {
        let Some(original) = corpus.frames.get(&n) else {
            continue;
        };
        let mut right = fixture(original);
        for row in right.rgba.chunks_exact_mut(original.width as usize * 4) {
            row.as_chunks_mut::<4>().0.reverse();
        }
        for scale in SCALES {
            let frame = scaled(&right, scale)?;
            corpus.cache.prepare(frame.width, frame.height)?;
            let action = corpus
                .cache
                .detect("snail_entity", &frame)
                .and_then(|r| corpus.cache.action_rect("snail_entity", r))
                .ok_or_else(|| problem(format!("missing mirrored snail {n} @ {scale}")))?;
            for (x, y) in [
                (action.x, action.y),
                (action.x + action.width - 1, action.y + action.height - 1),
            ] {
                let (x, y) = original_point(x, y, &frame, original);
                assert!(
                    inside(core, original.width - 1 - x, y),
                    "mirrored snail {n} @ {scale}: {action:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn seasonal_snails_land_on_body_and_claim_with_name_hidden_at_all_scales() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let mut cfg = isolated();
    cfg.features.auto_random_events = true;
    cfg.random_events.event_snail = true;
    cfg.privileges.ad_free_pass = true;
    for (entry, entity, reward, body, name_y) in [
        (2, 28, 29, (247, 504, 279, 529), 455),
        (66, 67, 68, (257, 524, 289, 542), 469),
        (66, XMAS_SNAIL, 68, (236, 672, 269, 690), 469),
        (XMAS_FAR, XMAS_FAR, 68, XMAS_FAR_CORE, 469),
        (XMAS_MID, XMAS_MID, 68, XMAS_MID_CORE, 469),
    ] {
        if ![entry, entity]
            .iter()
            .all(|n| corpus.frames.contains_key(n))
        {
            continue;
        }
        for scale in SCALES {
            let mut engine = AutomationEngine::new();
            let now = Instant::now();
            for (n, ms, id) in [
                (entry, 0, "event_snail"),
                (entity, 900, "snail_entity"),
                (reward, 1000, "claim_reward"),
            ] {
                let Some(original) = corpus.frames.get(&n) else {
                    // The reward page belongs to an optional older recording.
                    continue;
                };
                let mut source = fixture(original);
                if n == reward {
                    // Replace the entire season-specific name with parchment. Only
                    // the shared subtitle can identify this reward after this edit.
                    let i = ((name_y - TOP) * original.width + 161) as usize * 4;
                    let rgb = [original.rgba[i], original.rgba[i + 1], original.rgba[i + 2]];
                    paint(
                        &mut source,
                        Rect {
                            x: 176,
                            y: name_y - TOP,
                            width: 175,
                            height: 21,
                        },
                        rgb,
                    );
                }
                let frame = scaled(&source, scale)?;
                corpus.cache.prepare(frame.width, frame.height)?;
                let action = observe(
                    &mut engine,
                    &cfg,
                    &frame,
                    &corpus.cache,
                    now + Duration::from_millis(ms),
                )?
                .ok_or_else(|| problem(format!("{} @ {scale}: missing {id}", filename(n))))?;
                assert_eq!((action.id, action.kind), (id, ActionKind::Click));
                if id != "event_snail" {
                    let bounds = if id == "snail_entity" {
                        body
                    } else if n == 68 {
                        (204, 565, 338, 621)
                    } else {
                        (193, 546, 328, 609)
                    };
                    let r = action.bounds;
                    for (x, y) in [(r.x, r.y), (r.x + r.width - 1, r.y + r.height - 1)] {
                        let (x, y) = original_point(x, y, &frame, original);
                        assert!(
                            inside(bounds, x, y),
                            "client{n} @ {scale}: ({x},{y}) outside {bounds:?}"
                        );
                    }
                    if id == "snail_entity" {
                        // Grass around both creatures is green. The body, shell,
                        // scarf and outline at this annotated location are warmer.
                        for y in r.y..r.y + r.height {
                            for x in r.x..r.x + r.width {
                                let (xx, yy) = original_point(x, y, &frame, original);
                                let i = ((yy - TOP) * original.width + xx) as usize * 4;
                                let rgb = &original.rgba[i..i + 3];
                                assert!(
                                    rgb[1] <= rgb[0],
                                    "client{n} @ {scale}: grass at ({xx},{yy}): {rgb:?}"
                                );
                            }
                        }
                        assert!(inside_safe_scene(&frame, r));
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn travel_unavailable_cats_back_off_for_five_minutes() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    if !corpus.frames.contains_key(&66) {
        return Ok(());
    }
    let mut run = Flow::new(&mut corpus);
    for (daily, travel) in [(true, false), (false, true)] {
        run.c.tasks.travel_agency = travel;
        run.c.features.auto_daily_tasks = daily;
        for n in [66, 69, 70, 73, 74, 77] {
            run.idle(n, 0)?;
        }
    }
    run.c.features.auto_daily_tasks = true;
    run.c.tasks.travel_max_cats = 4;
    run.click(66, 0, "travel_entry")?;
    for (i, n) in [70, 71, 72].into_iter().enumerate() {
        let ms = 1000 + i as u64 * 2000;
        run.click(69, ms, "travel_claim_btn")?;
        run.idle(n, ms + 100)?;
        run.idle(n, ms + 599)?;
        let a = run.action(n, ms + 600)?;
        assert_eq!(
            (a.id, a.kind),
            ("travel_reward_popup", ActionKind::ClickBackdrop)
        );
        assert!(inside((205, 290, 260, 338), a.x, a.y + TOP));
    }
    for (i, (before, after)) in [(73, 74), (75, 76)].into_iter().enumerate() {
        let ms = 7000 + i as u64 * 3000;
        run.click(77, ms, "travel_depart_btn")?;
        run.click(before, ms + 500, "travel_quick_select")?;
        run.click(after, ms + 1500, "travel_confirm_btn")?;
    }
    run.click(77, 13000, "travel_depart_btn")?;
    run.reject(73, 14000, "travel_quick_select")?;
    run.click(73, 14100, "travel_quick_select")?;
    run.click(73, 15100, "travel_quick_select")?;
    run.idle(73, 15700)?;
    run.backdrop(73, 16400)?;
    run.backdrop(77, 17000)?;
    run.idle(66, 316999)?;
    run.click(66, 317000, "travel_entry")?;
    run.click(77, 318000, "travel_depart_btn")?;
    Ok(())
}

#[test]
fn travel_claims_dispatches_and_backs_off_on_exhaustion() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let mut cfg = isolated();
    cfg.features.auto_daily_tasks = true;
    cfg.tasks.travel_agency = true;
    let start = Instant::now();
    for scale in SCALES {
        for n in [70, 71, 72, 201, 204, 205] {
            let Some(original) = corpus.frames.get(&n) else {
                continue;
            };
            let frame = scaled(original, scale)?;
            corpus.cache.prepare(frame.width, frame.height)?;
            let mut engine = AutomationEngine::new();
            assert!(observe(&mut engine, &cfg, &frame, &corpus.cache, start)?.is_none());
            let action = observe(
                &mut engine,
                &cfg,
                &frame,
                &corpus.cache,
                start + Duration::from_millis(500),
            )?
            .ok_or_else(|| problem(format!("client{n} @ {scale}: missing reward dismissal")))?;
            assert_eq!(
                (action.id, action.kind),
                ("travel_reward_popup", ActionKind::ClickBackdrop)
            );
            assert_eq!(action.bounds, percent_rect(&frame, 39, 25, 8, 4));
            assert!(action.bounds.contains(action.x, action.y));
            let (x, y) = original_point(action.x, action.y, &frame, original);
            assert!(inside((205, 290, 268, 338), x, y));
            for row in action.bounds.y..action.bounds.y + action.bounds.height {
                let i = (row * frame.width + action.bounds.x) as usize;
                assert!(
                    frame.gray[i..i + action.bounds.width as usize]
                        .iter()
                        .all(|&l| l < 152)
                );
            }
        }
        let Some(original) = corpus.frames.get(&77) else {
            continue;
        };
        let frame = scaled(original, scale)?;
        corpus.cache.prepare(frame.width, frame.height)?;
        assert_eq!(corpus.cache.count("travel_in_progress", &frame), 1);
        assert_eq!(corpus.cache.count("travel_depart_btn", &frame), 2);
        cfg.tasks.travel_max_cats = 1;
        let mut engine = AutomationEngine::new();
        let a = observe(&mut engine, &cfg, &frame, &corpus.cache, start)?
            .ok_or_else(|| problem("no list dismissal"))?;
        assert_eq!(
            (a.id, a.kind),
            ("travel_list_marker", ActionKind::ClickBackdrop)
        );
        cfg.tasks.travel_max_cats = 3;
        let mut engine = AutomationEngine::new();
        let mut replay = |n, sec, expected| -> Result<()> {
            let original = corpus
                .frames
                .get(&n)
                .ok_or_else(|| problem("missing travel frame"))?;
            let frame = scaled(original, scale)?;
            corpus.cache.prepare(frame.width, frame.height)?;
            let at = start + Duration::from_secs(sec);
            let plan = engine.plan(&cfg, &frame, &mut RealDetector(&corpus.cache), at, true)?;
            let action = if let Some(plan) = plan {
                engine.finish_at(plan, Ok(()), at)?
            } else {
                None
            };
            assert_eq!(action.map(|a| a.id), expected, "client{n} @ {scale}");
            Ok(())
        };
        replay(69, 0, Some("travel_claim_btn"))?;
        replay(77, 1, Some("travel_depart_btn"))?;
        replay(73, 2, Some("travel_quick_select"))?;
        replay(74, 3, Some("travel_confirm_btn"))?;
        if corpus.frames.contains_key(&207) {
            replay(207, 4, Some("travel_refresh_free_btn"))?;
        }
        replay(77, 5, Some("travel_depart_btn"))?;
        replay(76, 6, Some("travel_confirm_btn"))?;
        replay(77, 7, Some("travel_list_marker"))?;
        replay(66, 306, None)?;
        replay(66, 307, Some("travel_entry"))?;
    }
    Ok(())
}

#[test]
fn travel_refresh_privileges_and_disabled_buttons_at_every_scale() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let Some(original) = corpus.frames.get(&207) else {
        return Ok(());
    };
    let mut cfg = isolated();
    cfg.features.auto_daily_tasks = true;
    cfg.tasks.travel_agency = true;
    assert!(corpus.cache.requires_ad_free("travel_refresh_ad_btn"));
    assert!(!corpus.cache.requires_ad_free("travel_refresh_free_btn"));
    for (pass, gray_ad, gray_free, expected) in [
        (true, false, false, "travel_refresh_ad_btn"),
        (false, false, false, "travel_refresh_free_btn"),
        (true, true, false, "travel_refresh_free_btn"),
        (true, true, true, "travel_list_marker"),
        (false, false, true, "travel_list_marker"),
    ] {
        cfg.privileges.ad_free_pass = pass;
        let mut source = fixture(original);
        for (disabled, left) in [(gray_ad, 145), (gray_free, 295)] {
            if disabled {
                for y in 819 - TOP..867 - TOP {
                    for x in left..left + 122 {
                        let i = (y * source.width + x) as usize;
                        source.rgba[4 * i..4 * i + 3].fill(original.gray[i]);
                    }
                }
            }
        }
        for scale in SCALES {
            let frame = scaled(&source, scale)?;
            corpus.cache.prepare(frame.width, frame.height)?;
            assert_eq!(
                corpus
                    .cache
                    .detect("travel_refresh_ad_btn", &frame)
                    .is_some(),
                !gray_ad
            );
            assert_eq!(
                corpus
                    .cache
                    .detect("travel_refresh_free_btn", &frame)
                    .is_some(),
                !gray_free
            );
            assert_eq!(corpus.cache.count("travel_in_progress", &frame), 0);
            let mut engine = AutomationEngine::new();
            let a = observe(&mut engine, &cfg, &frame, &corpus.cache, Instant::now())?
                .ok_or_else(|| problem("no empty-list action"))?;
            assert_eq!(a.id, expected, "pass={pass} @ {scale}");
            if expected == "travel_list_marker" {
                assert_eq!(a.kind, ActionKind::ClickBackdrop);
            } else {
                let (x, y) = original_point(a.x, a.y, &frame, original);
                let left = if expected == "travel_refresh_ad_btn" {
                    145
                } else {
                    295
                };
                assert!(inside((left, 820, left + 122, 866), x, y));
            }
        }
    }
    Ok(())
}

#[test]
fn travel_counts_multiple_in_progress_rows_at_every_scale() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let Some(original) = corpus.frames.get(&77) else {
        return Ok(());
    };
    let mut source = fixture(original);
    // Copy the actual third-row button onto successive depart buttons.
    for copies in 0..=2 {
        if copies > 0 {
            for y in 0..60 {
                let from = (original.width * (692 - TOP + y) + 358) as usize * 4;
                let to = (original.width * (458 - TOP + 117 * (copies - 1) + y) + 358) as usize * 4;
                source.rgba[to..to + 92 * 4].copy_from_slice(&original.rgba[from..from + 92 * 4]);
            }
        }
        for scale in SCALES {
            let frame = scaled(&source, scale)?;
            corpus.cache.prepare(frame.width, frame.height)?;
            assert_eq!(
                corpus.cache.count("travel_in_progress", &frame),
                (1 + copies) as usize
            );
            assert_eq!(
                corpus.cache.count("travel_depart_btn", &frame),
                (2 - copies) as usize
            );
        }
    }
    Ok(())
}

#[test]
fn travel_rows_stop_above_ad_and_refresh_at_every_scale() -> Result<()> {
    let Some(mut corpus) = Corpus::open()? else {
        return Ok(());
    };
    let mut cfg = isolated();
    cfg.features.auto_daily_tasks = true;
    cfg.tasks.travel_agency = true;
    for (n, button, rows) in [(69, "travel_claim_btn", 3), (77, "travel_depart_btn", 2)] {
        let Some(original) = corpus.frames.get(&n) else {
            continue;
        };
        for scale in SCALES {
            let mut source = fixture(original);
            let mut engine = AutomationEngine::new();
            let now = Instant::now();
            let mut remaining: Vec<_> = (0..rows).map(|row| 458 + 117 * row).collect();
            for step in 0..=rows {
                let frame = scaled(&source, scale)?;
                corpus.cache.prepare(frame.width, frame.height)?;
                let a = observe(
                    &mut engine,
                    &cfg,
                    &frame,
                    &corpus.cache,
                    now + Duration::from_secs(2 * u64::from(step)),
                )?
                .ok_or_else(|| {
                    problem(format!("client{n} @ {scale}: missing row action {step}"))
                })?;
                if remaining.is_empty() {
                    assert_eq!(
                        (a.id, a.kind),
                        ("travel_refresh_free_btn", ActionKind::Click)
                    );
                    assert_eq!(corpus.cache.count(button, &frame), 0);
                } else {
                    assert_eq!(corpus.cache.count(button, &frame), remaining.len());
                    assert_eq!((a.id, a.kind), (button, ActionKind::Click));
                    let r = a.bounds;
                    let (x1, y1) = original_point(r.x, r.y, &frame, original);
                    let (x2, y2) =
                        original_point(r.x + r.width - 1, r.y + r.height - 1, &frame, original);
                    let index = remaining.iter().position(|&y| x1>=359 && x2<450 && y1>=y && y2<y+61).ok_or_else(||problem(format!("client{n} @ {scale}: ({x1},{y1})..({x2},{y2}) outside available rows")))?;
                    let top = remaining.remove(index);
                    // Turn only this row grey, preserving its lettering. The bottom
                    // ad and refresh buttons stay teal throughout the empty-list test.
                    for y in top - TOP..top - TOP + 61 {
                        for x in 358..451 {
                            let i = (y * source.width + x) as usize;
                            source.rgba[4 * i..4 * i + 3].fill(original.gray[i]);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "release single-frame timing"]
fn bench_main_scene_single_frame() -> Result<()> {
    let Some(corpus) = Corpus::open()? else {
        return Ok(());
    };
    for n in [28, 12] {
        let frame = &corpus.frames[&n];
        let mut elapsed = Vec::new();
        for _ in 0..11 {
            let mut cache = stock_cache(Path::new(ROOT))?;
            cache.prepare(frame.width, frame.height)?;
            let start = Instant::now();
            for label in LABELS {
                std::hint::black_box(cache.detect_scored(label.id, frame));
            }
            elapsed.push(start.elapsed());
        }
        elapsed.sort_unstable();
        eprintln!(
            "client{n}.png {} templates, 11 cold scans min/median/max = {:.3}/{:.3}/{:.3} ms",
            LABELS.len(),
            elapsed[0].as_secs_f64() * 1000.,
            elapsed[5].as_secs_f64() * 1000.,
            elapsed[10].as_secs_f64() * 1000.
        );
    }
    Ok(())
}

#[test]
fn native_ocr_unavailable_language_returns_none() -> Result<()> {
    use autoladle::{
        platform::ocr::WindowsOcr,
        vision::ocr::{TextRecognizer, Title},
    };
    let mut ocr = WindowsOcr::for_language_tag("zz-Invalid");
    let frame = FrameBuffer::default();
    assert!(!ocr.is_available());
    assert_eq!(
        ocr.recognize_region(&frame, Title::Invite.region(&frame))?,
        None
    );
    Ok(())
}

#[test]
fn chinese_ocr_reads_local_capture_titles() -> Result<()> {
    use autoladle::{
        platform::ocr::WindowsOcr,
        vision::ocr::{self, TextRecognizer, Title},
    };
    let Some(corpus) = Corpus::open()? else {
        return Ok(());
    };
    let mut engine = WindowsOcr::try_chinese();
    if !engine.is_available() {
        eprintln!("SKIP Chinese OCR: Windows language unavailable");
        return Ok(());
    }
    for (n, title, owner) in [
        (12, Title::Jar, "jar_fairy"),
        (29, Title::Reward, "event_snail"),
        (57, Title::Invite, "invite"),
        (69, Title::Travel, "travel"),
        (COIN_BOX, Title::CoinInstruction, "coin instruction"),
        (COIN_RESULT, Title::CoinBox, "coin box"),
    ] {
        let Some(frame) = corpus.frames.get(&n) else {
            continue;
        };
        let text = engine
            .recognize_region(frame, title.region(frame))?
            .unwrap_or_default();
        eprintln!("client{n} {title:?} OCR {text:?}");
        assert!(
            match title {
                Title::CoinBox => ocr::coin_box_title(&text),
                Title::CoinInstruction => ocr::coin_instruction(&text),
                Title::Travel => ocr::travel_title(&text),
                Title::Invite => ocr::invite_title(&text),
                _ => ocr::reward_owner(&text).is_some_and(|(_, id)| id == owner),
            },
            "client{n}: {text}"
        );
    }
    struct Replay<'a> {
        detector: RealDetector<'a>,
        ocr: &'a mut WindowsOcr,
        calls: usize,
        generic_only: bool,
    }
    impl VisionDetector for Replay<'_> {
        fn detect(&mut self, f: &FrameBuffer, id: &'static str) -> Result<Option<Detection>> {
            if self.generic_only && matches!(id, "jar_reward_marker" | "jar_claim_reward") {
                return Ok(None);
            }
            self.detector.detect(f, id)
        }
        fn recognize_text(&mut self, f: &FrameBuffer, r: Rect) -> Result<Option<String>> {
            self.calls += 1;
            self.ocr.recognize_region(f, r)
        }
    }
    let frame = &corpus.frames[&12];
    let mut gray = fixture(frame);
    paint(
        &mut gray,
        Rect {
            x: 184,
            y: 547,
            width: 216,
            height: 43,
        },
        [128; 3],
    );
    assert!(gray.refresh_gray());
    let text = engine
        .recognize_region(&gray, Title::Jar.region(&gray))?
        .unwrap_or_default();
    assert!(ocr::reward_owner(&text).is_none(), "covered title {text}");
    let mut engine_state = AutomationEngine::new();
    let mut c = isolated();
    c.privileges.ad_free_pass = true;
    c.features.auto_random_events = true;
    c.random_events.jar_fairy = true;
    c.features.auto_collect_dishes = true;
    let mut cache = corpus.cache;
    let hud = &corpus.frames[&3];
    cache.prepare(hud.width, hud.height)?;
    let mut detector = Replay {
        detector: RealDetector(&cache),
        ocr: &mut engine,
        calls: 0,
        generic_only: false,
    };
    let now = Instant::now();
    let summoned = engine_state.step(
        &c,
        &corpus.frames[&3],
        &mut detector,
        &mut Recorder::default(),
        now,
    )?;
    assert_eq!(summoned.map(|a| a.id), Some("jar_fairy_entry"));
    assert_eq!(detector.calls, 0);
    cache.prepare(frame.width, frame.height)?;
    let mut detector = Replay {
        detector: RealDetector(&cache),
        ocr: &mut engine,
        calls: 0,
        generic_only: false,
    };
    assert_eq!(
        engine_state.step(
            &c,
            &gray,
            &mut detector,
            &mut Recorder::default(),
            now + Duration::from_millis(200)
        )?,
        None
    );
    assert_eq!(detector.calls, 1);
    let mut partial = fixture(frame);
    paint(
        &mut partial,
        Rect {
            x: 208,
            y: 555,
            width: 24,
            height: 30,
        },
        [237, 190, 75],
    );
    assert!(partial.refresh_gray());
    detector.generic_only = true;
    let action =
        AutomationEngine::new().step(&c, &partial, &mut detector, &mut Recorder::default(), now)?;
    let button = detector
        .detector
        .detect(&partial, "claim_reward")?
        .ok_or_else(|| problem("lost green jar button"))?;
    assert_eq!(
        action.map(|a| (a.id, a.bounds)),
        Some(("claim_reward", button.rect))
    );
    assert_eq!(detector.calls, 2);
    Ok(())
}

const KITTY_CAPTURES: [&str; 19] = [
    "client-1796653342859869300.png",
    "client-1796653352398716200.png",
    "client-1796653356092898800.png",
    "client-1796653360266589900.png",
    "client-1796653362572255900.png",
    "client-1796653364766437600.png",
    "client-1796653366648609300.png",
    "client-1796653367842720500.png",
    "client-1796653371989196400.png",
    "client-1796653375754601500.png",
    "client-1796653377884756800.png",
    "client-1796653379495456900.png",
    "client-1796653383682521900.png",
    "client-1796653388718048200.png",
    "client-1796653390869918600.png",
    "client-1796653393294060300.png",
    "client-1796653394717965200.png",
    "client-1796653396265746500.png",
    "client-1796653398731202800.png",
];
// Original client coordinates. A dimmed template may remain detectable behind
// an overlay, so the replay below also verifies which inputs the engine emits.
const KITTY_LABELS: &[Label] = &[
    label("baby_kitty_empty_food", &[8], (177, 352, 238, 418)),
    label("baby_kitty_empty_bag", &[8], (249, 352, 313, 418)),
    label("baby_kitty_empty_vehicle", &[8], (325, 352, 389, 418)),
    label("baby_kitty_entry", &[0, 1, 2, 3], (502, 536, 541, 578)),
    label("baby_kitty_nest", &[2, 3], (211, 455, 353, 583)),
    label("baby_kitty_reward_option", &[3], (318, 552, 386, 615)),
    label(
        "baby_kitty_title",
        &[4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18],
        (243, 152, 438, 201),
    ),
    label("baby_kitty_finish", &[4, 9, 14], (183, 778, 380, 832)),
    label("baby_kitty_magnet", &[5, 6], (85, 506, 478, 562)),
    label("baby_kitty_photo", &[6, 11, 16], (100, 649, 170, 719)),
    label("baby_kitty_album", &[7, 12, 17], (394, 480, 435, 523)),
    label("baby_kitty_prepare_tab", &[7, 12, 17], (76, 858, 280, 905)),
    label("baby_kitty_depart", &[8], (183, 778, 380, 832)),
    label("baby_kitty_away", &[13, 18], (175, 530, 386, 654)),
    label("baby_kitty_next", &[4, 9, 13, 14, 18], (475, 324, 506, 372)),
];

fn game_capture(name: &str) -> Result<FrameBuffer> {
    let image = image::open(Path::new(ROOT).join("captures").join(name))?.into_rgba8();
    let mut frame = FrameBuffer {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
        gray: Vec::new(),
    };
    assert!(frame.refresh_gray());
    assert_eq!(frame.strip_wechat_chrome(), TOP);
    Ok(frame)
}

#[test]
fn dec17_map_rewards_replay_at_five_scales() -> Result<()> {
    let dir = Path::new(ROOT).join("captures");
    let mut cache = stock_cache(Path::new(ROOT))?;
    for (event, steps) in [
        (
            "jar_fairy",
            &[
                (
                    "1797500010231022200",
                    0,
                    Some(("jar_fairy_entry", (285, 881, 324, 916))),
                ),
                (
                    "1797500011681530200",
                    1000,
                    Some(("claim_reward", (236, 659, 374, 711))),
                ),
            ][..],
        ),
        (
            "fairy_bottle",
            &[
                (
                    "1797500125518716700",
                    0,
                    Some(("fairy_bottle", (31, 611, 53, 639))),
                ),
                (
                    "1797500133671250700",
                    1000,
                    Some(("fairy_bottle_glow", (265, 496, 278, 509))),
                ),
                (
                    "1797500134879364400",
                    1500,
                    Some(("claim_reward", (205, 569, 338, 622))),
                ),
            ][..],
        ),
        (
            "frog_prince",
            &[
                (
                    "1797500139688846100",
                    0,
                    Some(("frog_prince", (24, 362, 61, 404))),
                ),
                ("1797500141219507300", 1000, None),
                (
                    "1797500141219507300",
                    1300,
                    Some(("frog_entity", (265, 528, 284, 541))),
                ),
                (
                    "1797500142282482600",
                    1800,
                    Some(("claim_reward", (205, 566, 338, 620))),
                ),
            ][..],
        ),
    ] {
        if !dir
            .join(format!("client-{}.png", steps[0].0))
            .try_exists()?
        {
            continue;
        }
        let mut cfg = isolated();
        cfg.privileges.ad_free_pass = true;
        cfg.features.auto_random_events = event != "fairy_bottle";
        cfg.map_events.fairy_bottle = event == "fairy_bottle";
        cfg.random_events.frog_prince = event == "frog_prince";
        cfg.random_events.jar_fairy = event == "jar_fairy";
        for scale in SCALES {
            let mut engine = AutomationEngine::new();
            let now = Instant::now();
            for &(stamp, ms, expected) in steps {
                let original = game_capture(&format!("client-{stamp}.png"))?;
                let frame = scaled(&original, scale)?;
                cache.prepare(frame.width, frame.height)?;
                let at = now + Duration::from_millis(ms);
                let action = observe(&mut engine, &cfg, &frame, &cache, at)?;
                // The jar title authorizes either its own x20 or the shared text crop.
                let actual = action.map(|a| match a.id {
                    "jar_claim_reward" if event == "jar_fairy" => "claim_reward",
                    id => id,
                });
                assert_eq!(actual, expected.map(|(id, _)| id), "{event}/{ms} @ {scale}");
                if let (Some(action), Some((_, area))) = (action, expected) {
                    assert_eq!(action.kind, ActionKind::Click);
                    let r = action.bounds;
                    for (x, y) in [(r.x, r.y), (r.x + r.width - 1, r.y + r.height - 1)] {
                        let (x, y) = original_point(x, y, &frame, &original);
                        assert!(
                            inside(area, x, y),
                            "{event}/{ms} @ {scale}: {r:?} ({x},{y})"
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn dec17_fairy_bottle_tracks_the_flash_through_all_wing_phases() -> Result<()> {
    let mut cache = stock_cache(Path::new(ROOT))?;
    for stamp in [
        "1797500125518716700",
        "1797500126269282800",
        "1797500127150544800",
        "1797500127928141000",
        "1797500128789084900",
        "1797500129581538800",
        "1797500130317297200",
        "1797500131067747900",
        "1797500131855548500",
        "1797500132483756800",
        "1797500133261567200",
        "1797500133671250700",
    ] {
        let name = format!("client-{stamp}.png");
        if !Path::new(ROOT).join("captures").join(&name).try_exists()? {
            continue;
        }
        let original = game_capture(&name)?;
        for scale in SCALES {
            let frame = scaled(&original, scale)?;
            cache.prepare(frame.width, frame.height)?;
            assert!(cache.detect("fairy_bottle", &frame).is_some());
            assert!(cache.detect("fairy_bottle_reward_marker", &frame).is_none());
            let id = "fairy_bottle_glow";
            let core = cache
                .detect(id, &frame)
                .and_then(|r| cache.action_rect(id, r))
                .ok_or_else(|| problem(format!("lost flash {name} @ {scale}")))?;
            let (x, y) = original_point(
                core.x + core.width / 2,
                core.y + core.height / 2,
                &frame,
                &original,
            );
            assert!(
                inside((268, 499, 275, 506), x, y),
                "{name} @ {scale}: {core:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn baby_kitty_house_real_capture_replay() -> Result<()> {
    let root = Path::new(ROOT);
    let dir = root.join("captures");
    if !KITTY_CAPTURES.iter().any(|name| dir.join(name).is_file()) {
        return Ok(());
    }
    let mut frames = KITTY_CAPTURES
        .iter()
        .map(|name| game_capture(name))
        .collect::<Result<Vec<_>>>()?;
    // The capture burst omits three short-lived states. Copy only the house
    // numeral between actual frames to replay the three houses continuously.
    // Indices 19..21 are composites, indices 0..18 remain the original PNGs.
    for (state, house) in [(13, 4), (8, 9), (8, 14)] {
        let mut composite = fixture(&frames[state]);
        for y in 102..142 {
            let start = ((y * composite.width + 170) * 4) as usize;
            let end = start + 40 * 4;
            composite.rgba[start..end].copy_from_slice(&frames[house].rgba[start..end]);
        }
        assert!(composite.refresh_gray());
        frames.push(composite);
    }
    let mut cache = stock_cache(root)?;
    let mut cfg = isolated();
    cfg.features.auto_daily_tasks = true;
    cfg.tasks.baby_kitty_home = true;
    cfg.privileges.ad_free_pass = false;
    for scale in SCALES {
        let resized = frames
            .iter()
            .map(|f| scaled(f, scale))
            .collect::<Result<Vec<_>>>()?;
        for (i, frame) in resized.iter().take(KITTY_CAPTURES.len()).enumerate() {
            cache.prepare(frame.width, frame.height)?;
            assert!(
                cache.detect("frog_entity", frame).is_none(),
                "false frog on kitty {i} @ {scale}"
            );
            assert_eq!(
                cache.detect("baby_kitty_nest", frame).is_some(),
                matches!(i, 2 | 3),
                "nest on kitty {i} @ {scale}"
            );
            for l in KITTY_LABELS
                .iter()
                .filter(|l| l.present.contains(&(i as u8)))
            {
                let r = cache.detect(l.id, frame).ok_or_else(|| {
                    problem(format!("{} at {scale} missing {}", KITTY_CAPTURES[i], l.id))
                })?;
                let (x, y) =
                    original_point(r.x + r.width / 2, r.y + r.height / 2, frame, &frames[i]);
                assert!(inside(l.area, x, y), "{i} {scale} {} ({x},{y})", l.id);
            }
            if i >= 4 {
                for id in ["camera_preview", "share_success", "baby_kitty_entry"] {
                    assert!(cache.detect(id, frame).is_none(), "{i} {id}");
                }
            }
            if i < 4 {
                for id in [
                    "travel_entry",
                    "cat_gift_entry",
                    "cat_play_entry",
                    "baby_kitty_title",
                ] {
                    assert!(cache.detect(id, frame).is_none(), "{i} {id}");
                }
            }
        }
        for name in [
            "client-1796363522469580800.png",
            "client-1796307020705383400.png",
        ] {
            let old = scaled(&game_capture(name)?, scale)?;
            cache.prepare(old.width, old.height)?;
            assert!(
                cache.detect("baby_kitty_entry", &old).is_none(),
                "{name} @ {scale}"
            );
        }
        let both = game_capture("client13.png")?;
        let f = scaled(&both, scale)?;
        cache.prepare(f.width, f.height)?;
        for (id, area) in [
            ("baby_kitty_entry", (461, 574, 509, 617)),
            ("travel_entry", (462, 520, 511, 574)),
        ] {
            let rect = cache
                .detect(id, &f)
                .ok_or_else(|| problem(format!("{id} missing on dual-entry HUD at {scale}")))?;
            let (x, y) =
                original_point(rect.x + rect.width / 2, rect.y + rect.height / 2, &f, &both);
            assert!(inside(area, x, y), "{id} at ({x},{y})");
        }
        cache.prepare(resized[0].width, resized[0].height)?;
        let mut engine = AutomationEngine::new();
        let origin = Instant::now();
        for (step, (i, expected)) in [
            (0, Some("baby_kitty_entry")),
            (1, None),
            (2, None), // first observation during the pan
            (2, Some("baby_kitty_nest")),
            (3, Some("baby_kitty_reward_option")),
            (4, Some("baby_kitty_finish")),
            (5, None),
            (6, None),
            (6, Some("baby_kitty_photo")),
            (7, Some("baby_kitty_prepare_tab")),
            (8, Some("baby_kitty_depart")),
            (19, Some("baby_kitty_next")),
            (9, Some("baby_kitty_finish")),
            (10, None),
            (11, None),
            (11, Some("baby_kitty_photo")),
            (12, Some("baby_kitty_prepare_tab")),
            (20, Some("baby_kitty_depart")),
            (13, Some("baby_kitty_next")),
            (13, None),
            (14, Some("baby_kitty_finish")),
            (15, None),
            (16, None),
            (16, Some("baby_kitty_photo")),
            (17, Some("baby_kitty_prepare_tab")),
            (21, Some("baby_kitty_depart")),
            (18, Some("baby_kitty_title")),
        ]
        .into_iter()
        .enumerate()
        {
            let now = origin + Duration::from_secs(step as u64 * 2);
            let action = if let Some(plan) =
                engine.plan(&cfg, &resized[i], &mut RealDetector(&cache), now, true)?
            {
                engine.finish_at(plan, Ok(()), now)?
            } else {
                None
            };
            assert_eq!(
                action.map(|a| a.id),
                expected,
                "capture index {i} @ {scale}, step {step}"
            );
            if let Some(a) = action {
                let bounds = if a.kind == ActionKind::ClickBackdrop {
                    (0, TOP, 562, TOP + 70)
                } else {
                    KITTY_LABELS
                        .iter()
                        .find(|l| l.id == a.id)
                        .ok_or_else(|| problem(a.id))?
                        .area
                };
                for (x, y) in [
                    (a.bounds.x, a.bounds.y),
                    (
                        a.bounds.x + a.bounds.width - 1,
                        a.bounds.y + a.bounds.height - 1,
                    ),
                ] {
                    let (x, y) = original_point(x, y, &resized[i], &frames[i]);
                    assert!(inside(bounds, x, y), "{i} {scale} {a:?} at ({x},{y})");
                }
            }
        }
    }
    Ok(())
}

const DEC18_INPUT: &str = "20261218-192525-input";
const DEC18_MENU: &str = "client-1797593131318957600.png";
const DEC18_GEMS: &str = "client-1797593134694255500.png";

#[test]
fn dec18_shutter_on_rails_and_snow_needs_the_cyan_rim() -> Result<()> {
    let mut cache = stock_cache(Path::new(ROOT))?;
    let mut cfg = isolated();
    cfg.features.auto_random_events = true;
    cfg.random_events.camera_mission = true;
    for n in 0..20 {
        let Some(original) = recorded_frame("20261218-192225-stall", n)? else {
            return Ok(());
        };
        assert_eq!(original.chrome_top_px(), 0);
        let scales: &[u32] = if matches!(n, 0 | 19) {
            &SCALES
        } else {
            &[1000]
        };
        for &scale in scales {
            let f = scaled(&original, scale)?;
            cache.prepare(f.width, f.height)?;
            let (raw, score) = cache
                .detect_scored("camera_shutter", &f)
                .ok_or_else(|| problem(format!("shutter f{n} @ {scale}")))?;
            let core = cache
                .action_rect("camera_shutter", raw)
                .ok_or_else(|| problem("no shutter core"))?;
            for (x, y) in [
                (core.x, core.y),
                (core.x + core.width - 1, core.y + core.height - 1),
            ] {
                let (x, y) = original_point(x, y, &f, &original);
                assert!(
                    x.abs_diff(276) <= 7 && y.abs_diff(821) <= 7,
                    "{n} {scale} {core:?}"
                );
            }
            if n == 0 {
                let a = observe(
                    &mut AutomationEngine::new(),
                    &cfg,
                    &f,
                    &cache,
                    Instant::now(),
                )?
                .ok_or_else(|| problem("no shutter action"))?;
                assert_eq!((a.id, a.bounds), ("camera_shutter", core));
                println!("Dec 18 shutter {scale}: {score:.5} {raw:?} -> {core:?}");
            }
        }
        if n == 0 {
            let mut no_ring = fixture(&original);
            paint(
                &mut no_ring,
                Rect {
                    x: 230,
                    y: 720,
                    width: 92,
                    height: 92,
                },
                [0, 255, 255],
            );
            assert!(no_ring.refresh_gray());
            cache.prepare(552, 955)?;
            assert!(cache.detect("camera_shutter", &no_ring).is_none());
            let mut no_bubble = fixture(&original);
            paint(
                &mut no_bubble,
                Rect {
                    x: 230,
                    y: 680,
                    width: 94,
                    height: 40,
                },
                [245; 3],
            );
            assert!(no_bubble.refresh_gray());
            assert!(cache.detect("camera_shutter", &no_bubble).is_some());
        }
    }
    Ok(())
}

#[test]
fn dec18_clipboard_tracks_its_own_badge_across_sidebar_slots() -> Result<()> {
    let mut cache = stock_cache(Path::new(ROOT))?;
    let mut cfg = isolated();
    cfg.features.auto_daily_tasks = true;
    cfg.tasks.daily_mission = true;
    for n in [0, 2] {
        let Some(hud) = recorded_frame(DEC18_INPUT, n)? else {
            return Ok(());
        };
        for scale in SCALES {
            let f = scaled(&hud, scale)?;
            cache.prepare(f.width, f.height)?;
            assert!(cache.detect("camera_shutter", &f).is_none());
            let a = observe(
                &mut AutomationEngine::new(),
                &cfg,
                &f,
                &cache,
                Instant::now(),
            )?
            .ok_or_else(|| problem(format!("clipboard missing {n} @ {scale}")))?;
            let (x, y) = original_point(a.x, a.y, &f, &hud);
            assert_eq!(a.id, "daily_mission");
            assert!(inside((494, 231, 529, 267), x, y));
        }
        let mut clean = fixture(&hud);
        paint(
            &mut clean,
            Rect {
                x: 516,
                y: 175,
                width: 15,
                height: 15,
            },
            [220; 3],
        );
        assert!(clean.refresh_gray());
        cache.prepare(hud.width, hud.height)?;
        assert!(cache.detect("daily_mission", &clean).is_none());
        // Leave the unbadged clipboard and the other red dots in place.
        for top in [55, 115, 235, 355, 415] {
            let mut shifted = fixture(&clean);
            for dy in 0..41 {
                let src = ((174 + dy) * hud.width + 491) as usize * 4;
                let dst = ((top + dy) * hud.width + 491) as usize * 4;
                shifted.rgba[dst..dst + 164].copy_from_slice(&hud.rgba[src..src + 164]);
            }
            assert!(shifted.refresh_gray());
            let r = cache
                .detect("daily_mission", &shifted)
                .ok_or_else(|| problem(format!("slot {top}")))?;
            assert!(r.contains(509, top + 24));
        }
    }
    Ok(())
}

#[test]
fn dec18_toolbar_reassembled_with_snow_frames() -> Result<()> {
    let path = Path::new(ROOT).join("captures").join(DEC18_MENU);
    if !path.try_exists()? {
        return Ok(());
    }
    let header = image::open(path)?.into_rgba8();
    // The original detector overcropped frames 15 and 19. Join the real
    // toolbar to the retained bright rows without inventing the lost pixels.
    for n in [15, 19] {
        let Some(mut f) = recorded_frame("20261218-192300-input", n)? else {
            return Ok(());
        };
        assert_eq!(f.chrome_top_px(), 0);
        let h = f.height;
        let mut rgba = header.as_raw()[..(TOP * f.width * 4) as usize].to_vec();
        rgba.extend_from_slice(&f.rgba);
        f.rgba = rgba;
        f.height += TOP;
        assert!(f.refresh_gray());
        assert_eq!(f.strip_wechat_chrome(), TOP);
        assert_eq!(f.height, h);
    }
    Ok(())
}

const DAILY_CAPTURES: &[&str] = &[
    "client-1797321691105870900.png",
    "client-1797321693821774800.png",
    "client-1797321700445359300.png",
    "client-1797321701314417300.png",
    "client-1797321702460646300.png",
    "client-1797321704822679800.png",
    "client-1797321708021695000.png",
    "client-1797321712978200900.png",
    "client-1797321714389026000.png",
    "client-1797321716547380000.png",
    "client-1797321721307310200.png",
];
// Frame zero is an already-cropped HUD. Other annotations include the client toolbar.
const DAILY_LABELS: &[Label] = &[
    label("daily_menu_hud", &[0], (477, 698, 518, 745)),
    label("daily_gem_hud", &[0], (280, 65, 308, 97)),
    label("daily_menu_panel", &[1], (205, 242, 258, 296)),
    label("daily_chest_entry", &[1], (286, 244, 338, 294)),
    label(
        "daily_chest_page",
        &[2, 3, 4, 5, 6, 7],
        (110, 819, 440, 852),
    ),
    label("daily_chest_single", &[2, 7], (118, 706, 153, 743)),
    label("daily_chest_ad", &[2], (120, 733, 262, 786)),
    label("daily_chest_timer", &[7], (163, 759, 220, 783)),
    label("daily_chest_open", &[4, 5, 6], (210, 555, 345, 648)),
    label("daily_gem_card", &[8, 9, 10], (105, 317, 171, 347)),
    label("daily_gem_ticket", &[8], (82, 396, 137, 425)),
    label("daily_gem_ad", &[8], (82, 423, 192, 455)),
    label("daily_gem_timer", &[10], (109, 428, 161, 453)),
    label("daily_gem_receipt", &[9], (211, 496, 327, 522)),
    label("daily_gem_confirm", &[9], (210, 563, 332, 617)),
];

#[test]
fn dec18_partial_quotas_without_badges_and_ticket_vetoes() -> Result<()> {
    let root = Path::new(ROOT);
    let mut cache = stock_cache(root)?;
    for (name, id) in [
        (DEC18_MENU, "daily_chest_entry"),
        (DEC18_GEMS, "daily_gem_ad"),
    ] {
        if root.join("captures").join(name).try_exists()? {
            let f = game_capture(name)?;
            cache.prepare(f.width, f.height)?;
            assert!(cache.detect(id, &f).is_some());
            assert!(cache.detect("camera_shutter", &f).is_none());
        }
    }
    let Some(hud) = recorded_frame(DEC18_INPUT, 0)? else {
        return Ok(());
    };
    let Some(menu) = recorded_frame(DEC18_INPUT, 1)? else {
        return Ok(());
    };
    let Some(gems) = recorded_frame(DEC18_INPUT, 3)? else {
        return Ok(());
    };
    let mut cfg = isolated();
    cfg.features.auto_daily_tasks = true;
    cfg.privileges.ad_free_pass = true;
    cfg.tasks.daily_free_gems = true;
    cfg.tasks.daily_treasure_chest = true;
    let start = Instant::now();
    for scale in SCALES {
        let mut engine = AutomationEngine::new();
        for (ms, original, expected) in [
            (0, &hud, "daily_menu_hud"),
            (1000, &menu, "daily_chest_entry"),
            // Return to the HUD after the chest navigation times out.
            (8000, &hud, "daily_gem_hud"),
            (9000, &gems, "daily_gem_ad"),
            (9500, &gems, ""),
        ] {
            let f = scaled(original, scale)?;
            cache.prepare(f.width, f.height)?;
            let now = start + Duration::from_millis(ms);
            let plan = engine.plan(&cfg, &f, &mut RealDetector(&cache), now, true)?;
            assert_eq!(
                plan.as_ref().map_or("", |p| p.action().id),
                expected,
                "{ms} @ {scale}"
            );
            if let Some(p) = plan {
                if expected == "daily_gem_ad" {
                    let a = p.action();
                    let (x, y) = original_point(a.x, a.y, &f, original);
                    assert!(inside((88, 423, 198, 455), x, y));
                }
                engine.finish_at(p, Ok(()), now)?;
            }
        }
    }
    // Keep the play icon and gold text, remove only infinity.
    let mut missing = fixture(&gems);
    paint(
        &mut missing,
        Rect {
            x: 112,
            y: 348,
            width: 23,
            height: 16,
        },
        [233, 219, 201],
    );
    assert!(missing.refresh_gray());
    cache.prepare(missing.width, missing.height)?;
    assert!(cache.detect("daily_gem_ticket", &missing).is_none());
    assert!(cache.detect("daily_gem_ad", &missing).is_some());
    cfg.tasks.daily_treasure_chest = false;
    let mut engine = AutomationEngine::new();
    let p = engine
        .plan(&cfg, &hud, &mut RealDetector(&cache), start, true)?
        .ok_or_else(|| problem("gem HUD"))?;
    engine.finish_at(p, Ok(()), start)?;
    let p = engine.plan(
        &cfg,
        &missing,
        &mut RealDetector(&cache),
        start + Duration::from_secs(1),
        true,
    )?;
    assert!(p.is_none_or(|p| p.action().kind == ActionKind::ClickBackdrop));
    Ok(())
}

#[test]
fn daily_free_captures() -> Result<()> {
    let root = Path::new(ROOT);
    if !DAILY_CAPTURES
        .iter()
        .any(|name| root.join("captures").join(name).is_file())
    {
        return Ok(());
    }
    let mut frames = DAILY_CAPTURES
        .iter()
        .map(|name| game_capture(name))
        .collect::<Result<Vec<_>>>()?;
    let home = recorded_frame("20261214-205123-platform", 19)?;
    let mut cache = stock_cache(root)?;
    // Partial quotas lose the badge but keep their ticket and button.
    for (index, id, x, y) in [
        (0, "daily_chest_entry", 324, 255),
        (1, "daily_chest_ad", 236, 741),
        (7, "daily_gem_ad", 186, 424),
    ] {
        let f = &mut frames[index];
        paint(
            f,
            Rect {
                x: x - 6,
                y: y - TOP - 6,
                width: 13,
                height: 13,
            },
            [180, 180, 180],
        );
        assert!(f.refresh_gray());
        cache.prepare(f.width, f.height)?;
        assert!(cache.detect(id, f).is_some(), "{id} without badge");
        // Replay the complete ad and receipt flows on the unbadged frames.
        if id == "daily_chest_ad" {
            let mut f = fixture(f);
            // Erase the entire 4/5 counter including the slash. Neither a
            // different numeral nor horizontal recentering may affect the hit.
            paint(
                &mut f,
                Rect {
                    x: 170,
                    y: 706,
                    width: 42,
                    height: 21,
                },
                [144, 228, 149],
            );
            assert!(f.refresh_gray());
            for scale in SCALES {
                let resized = scaled(&f, scale)?;
                cache.prepare(resized.width, resized.height)?;
                assert!(cache.detect(id, &resized).is_some(), "{id} @ {scale}");
            }
            paint(
                &mut f,
                Rect {
                    x: 192,
                    y: 685,
                    width: 25,
                    height: 20,
                },
                [144, 228, 149],
            );
            assert!(f.refresh_gray());
            cache.prepare(f.width, f.height)?;
            assert!(cache.detect(id, &f).is_none(), "play without infinity");
        }
    }
    for scale in SCALES {
        for (i, f) in home
            .iter()
            .map(|f| (0, f))
            .chain(frames.iter().enumerate().map(|(i, f)| (i + 1, f)))
        {
            let frame = scaled(f, scale)?;
            cache.prepare(frame.width, frame.height)?;
            for l in DAILY_LABELS {
                let r = cache.detect(l.id, &frame);
                assert_eq!(
                    r.is_some(),
                    l.present.contains(&(i as u8)),
                    "{i} @ {scale} {}",
                    l.id
                );
                if let Some(r) = r {
                    let (x, y) = original_point(r.x + r.width / 2, r.y + r.height / 2, &frame, f);
                    assert!(
                        inside(l.area, x, y),
                        "{i} @ {scale} {} center {x},{y}",
                        l.id
                    );
                }
            }
            if matches!(i, 8 | 10) {
                assert!(cache.detect("store_marker", &frame).is_some());
            }
        }
        if let Some(home) = home.as_ref() {
            let mut cfg = isolated();
            cfg.features.auto_daily_tasks = true;
            cfg.privileges.ad_free_pass = true;
            cfg.tasks.daily_treasure_chest = true;
            cfg.tasks.daily_free_gems = true;
            let start = Instant::now();
            let mut engine = AutomationEngine::new();
            for (ms, i, id) in [
                (0, 0, "daily_menu_hud"),
                (1000, 1, "daily_chest_entry"),
                (2000, 2, "daily_chest_ad"),
                (2500, 3, ""),
                (3500, 4, ""),
                (5100, 5, "daily_chest_open"),
                (6000, 6, "daily_chest_open"),
                (6500, 7, "daily_chest_page"),
                (7500, 0, "daily_gem_hud"),
                (8500, 8, "daily_gem_ad"),
                (9300, 9, "daily_gem_confirm"),
                (9800, 10, "store_marker"),
                (11000, 0, ""),
            ] {
                let orig = if i == 0 { home } else { &frames[i - 1] };
                let f = scaled(orig, scale)?;
                cache.prepare(f.width, f.height)?;
                // Keep input and observation on the simulated clock even on
                // heavily loaded hosts running the entire corpus concurrently.
                let now = start + Duration::from_millis(ms);
                let a = if let Some(plan) =
                    engine.plan(&cfg, &f, &mut RealDetector(&cache), now, true)?
                {
                    engine.finish_at(plan, Ok(()), now)?
                } else {
                    None
                };
                assert_eq!(
                    a.map_or("", |a| a.id),
                    id,
                    "{i} @ {scale} {}",
                    engine.debug_summary()
                );
                if let Some(a) = a {
                    let r = a.bounds;
                    for (x, y) in [
                        (r.x, r.y),
                        (r.x + r.width - 1, r.y + r.height - 1),
                        (a.x, a.y),
                    ] {
                        let (x, y) = original_point(x, y, &f, orig);
                        if a.kind == ActionKind::ClickBackdrop {
                            assert!(y < 125);
                        }
                        if i == 2 {
                            assert!(inside((120, 733, 262, 786), x, y));
                        }
                        if i == 8 {
                            assert!(inside((82, 423, 192, 455), x, y));
                        }
                        if i == 9 {
                            assert!(inside((210, 563, 332, 595), x, y));
                        }
                        if (2..=7).contains(&i) {
                            assert!(!inside((276, 710, 425, 790), x, y));
                        }
                        if (8..=10).contains(&i) {
                            assert!(!inside((206, 420, 470, 460), x, y));
                            assert!(!inside((71, 594, 470, 636), x, y));
                            assert!(!inside((70, 764, 202, 803), x, y));
                            assert!(y < 881);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

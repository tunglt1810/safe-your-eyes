use crate::policies::{DndContext, normalize_process_stem};

const EXCLUDED_MEETING_PROCESSES: &[&str] = &[
    "siri",
    "sirincservice",
    "corespeechd",
    "speechrecognition",
    "com.apple.speechrecognitioncore",
    "dictation",
    "voicememos",
    "com.apple.voicememos",
    "audacity",
    "garageband",
    "logic pro",
    "obs",
    "obs64",
    "krisp",
    "voicemeeter",
    "voicemeeterpro",
    "voicemeeter8",
    "nvidia broadcast",
    "coreaudiod",
    "audiomxd",
    "pavucontrol",
    "gnome-control-center",
    "pulseaudio",
    "pipewire",
    "wireplumber",
    "easyeffects",
    "pulseeffects",
    "cava",
];

const EXCLUDED_VIRTUAL_DEVICES: &[&str] = &[
    "blackhole",
    "loopback",
    "soundflower",
    "vb-cable",
    "cable output",
    "cable input",
    "virtual audio",
    "obs virtual camera",
    "obs-camera",
    "krisp",
    "ndi video",
    "mmhmm",
    "snap camera",
    "zoomaudiodevice",
    "teams audio",
    "background music",
    "existential audio",
    "screaming bee",
];

const KNOWN_COMMUNICATION_APPS: &[&str] = &[
    "zoom",
    "cphost",
    "cpthost",
    "ms-teams",
    "ms-teams_modulehost",
    "teams",
    "teams-for-linux",
    "webex",
    "ciscocollabhost",
    "slack",
    "discord",
    "discordptb",
    "discordcanary",
    "zalo",
    "telegram",
    "whatsapp",
    "skype",
    "facetime",
    "lark",
    "feishu",
    "viber",
    "signal",
    "element",
    "gotomeeting",
    "ringcentral",
    "bluejeans",
    "chime",
    "amazon chime",
    "line",
    "kakaotalk",
    "wechat",
    "messenger",
];

const BROWSER_PROCESSES: &[&str] = &[
    "chrome", "chromium", "msedge", "firefox", "brave", "arc", "vivaldi", "opera", "safari", "zen",
    "waterfox",
];

const BROWSER_TITLE_SUFFIXES: &[&str] = &[
    " - google chrome",
    " - microsoft edge",
    " — mozilla firefox",
    " - mozilla firefox",
    " - zen browser",
    " - brave",
    " - chromium",
    " - waterfox",
    " - vivaldi",
    " - chrome",
    " - firefox",
    " - safari",
    " - opera",
    " - edge",
    " - arc",
    " - zen",
];

const STATIC_PAGE_PHRASES: &[&str] = &[
    "pricing",
    "documentation",
    "download",
    "tutorial",
    "sign in",
    "log in",
    "login",
    "help center",
    "video conferencing",
];

const IDLE_TEAMS_TABS: &[&str] = &[
    "chat",
    "new chat",
    "activity",
    "calendar",
    "teams",
    "teams and channels",
    "files",
    "onedrive",
    "calls",
    "approvals",
    "shifts",
    "tasks",
    "search",
    "settings",
    "apps",
    "help",
    "sign in",
    "login",
    "trò chuyện",
    "cuộc trò chuyện mới",
    "hoạt động",
    "lịch",
    "nhóm",
    "nhóm và kênh",
    "tệp",
    "cuộc gọi",
    "cài đặt",
    "ứng dụng",
    "trợ giúp",
    "đăng nhập",
];

fn normalized_stem(name: Option<&str>) -> Option<String> {
    name.map(normalize_process_stem).filter(|s| !s.is_empty())
}

fn matches_process_list(name: Option<&str>, list: &[&str]) -> bool {
    normalized_stem(name)
        .as_deref()
        .is_some_and(|stem| list.contains(&stem))
}

#[must_use]
pub fn is_excluded_meeting_process(name: Option<&str>) -> bool {
    matches_process_list(name, EXCLUDED_MEETING_PROCESSES)
}

#[must_use]
pub fn is_excluded_virtual_device(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    !lower.is_empty()
        && EXCLUDED_VIRTUAL_DEVICES
            .iter()
            .any(|pattern| lower.contains(pattern))
}

#[must_use]
pub fn is_known_communication_app(name: Option<&str>) -> bool {
    matches_process_list(name, KNOWN_COMMUNICATION_APPS)
}

#[must_use]
pub fn call_helper_owner_app(name: Option<&str>) -> Option<&'static str> {
    match normalized_stem(name).as_deref() {
        Some("cpthost") => Some("zoom"),
        _ => None,
    }
}

#[must_use]
pub fn is_active_call_helper_process(name: Option<&str>) -> bool {
    call_helper_owner_app(name).is_some()
}

#[must_use]
pub fn is_meeting_window_title(process_name: Option<&str>, title: &str) -> bool {
    let stem = normalized_stem(process_name);
    let is_browser = stem
        .as_deref()
        .is_some_and(|s| BROWSER_PROCESSES.contains(&s));
    let is_comm_app = stem
        .as_deref()
        .is_some_and(|s| KNOWN_COMMUNICATION_APPS.contains(&s));
    if !is_browser && !is_comm_app {
        return false;
    }

    let trimmed = title.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_lowercase();
    let tab = if is_browser {
        strip_browser_suffix(&lower)
    } else {
        lower.as_str()
    };

    if has_google_meet_title(tab) {
        return true;
    }
    if has_teams_meeting_title(tab, stem.as_deref()) {
        return true;
    }
    if has_slack_huddle_title(tab, stem.as_deref()) {
        return true;
    }
    if is_static_page_title(tab) {
        return false;
    }
    let clean = strip_leading_unread_badge(tab);
    // Native Zoom keeps "Zoom Workplace" on its idle lobby window; only treat it as a meeting
    // signal inside browsers where Zoom Web Client mounts live sessions under that title.
    if clean.contains("zoom meeting")
        || (is_browser
            && (clean == "zoom workplace"
                || clean.ends_with("- zoom workplace")
                || clean.ends_with("| zoom workplace")))
    {
        return true;
    }
    if has_webex_meeting_title(clean) || has_jitsi_meeting_title(clean) {
        return true;
    }
    has_gather_meeting_title(clean)
}

#[must_use]
pub fn is_meeting_context(ctx: &DndContext) -> bool {
    ctx.meeting_detected || is_active_call_helper_process(ctx.active_process_name.as_deref())
}

fn strip_browser_suffix(lower_title: &str) -> &str {
    for suffix in BROWSER_TITLE_SUFFIXES {
        if let Some(stripped) = lower_title.strip_suffix(suffix) {
            return stripped.trim();
        }
    }
    lower_title
}

fn strip_leading_unread_badge(text: &str) -> &str {
    let trimmed = text.trim();
    for (open, close) in [('(', ')'), ('[', ']')] {
        if let Some(rest) = trimmed.strip_prefix(open)
            && let Some((digits, after)) = rest.split_once(close)
            && !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit() || c == '+')
        {
            return after.trim();
        }
    }
    trimmed
}

fn is_static_page_title(tab: &str) -> bool {
    STATIC_PAGE_PHRASES
        .iter()
        .any(|phrase| tab.contains(phrase))
        || tab
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word == "docs")
}

fn has_google_meet_title(tab: &str) -> bool {
    for marker in ["meet - ", "meet – "] {
        if let Some(idx) = tab.find(marker) {
            let prefix = tab[..idx].trim();
            let rest = tab[idx + marker.len()..].trim();
            // Reject "Google Meet - <page>" static/landing titles and arbitrary prose;
            // live Google Meet tabs start with "Meet - " (optionally preceded by a count/icon badge).
            if !rest.is_empty()
                && !prefix.ends_with("google")
                && (prefix.is_empty() || !prefix.chars().any(char::is_alphabetic))
            {
                return true;
            }
        }
    }
    if let Some((before, _)) = tab.split_once("| google meet") {
        let before_trimmed = before.trim();
        return !before_trimmed.is_empty() && !is_static_page_title(before_trimmed);
    }
    false
}

fn has_teams_meeting_title(tab: &str, stem: Option<&str>) -> bool {
    let clean = strip_leading_unread_badge(tab);
    let is_teams_proc = matches!(stem, Some("ms-teams" | "teams" | "teams-for-linux"));
    if is_teams_proc && (clean.starts_with("call with ") || clean.starts_with("cuộc gọi với "))
    {
        return !is_static_page_title(clean);
    }
    if !clean.contains("microsoft teams") || is_static_page_title(clean) {
        return false;
    }
    if clean.contains("call with ") || clean.contains("cuộc gọi với ") {
        return true;
    }
    if let Some((prefix, after)) = clean.split_once("| microsoft teams") {
        if !after.trim().is_empty() {
            return false;
        }
        let subject = strip_leading_unread_badge(prefix);
        return !subject.is_empty()
            && !subject.contains('|')
            && !IDLE_TEAMS_TABS.contains(&subject);
    }
    false
}

fn has_webex_meeting_title(clean: &str) -> bool {
    if clean.contains("webex meeting") {
        return true;
    }
    for sep in ["| cisco webex", "| webex", "- cisco webex"] {
        if let Some((before, after)) = clean.split_once(sep) {
            let room = before.trim();
            if !room.is_empty() && after.trim().is_empty() && !is_static_page_title(room) {
                return true;
            }
        }
    }
    false
}

fn has_jitsi_meeting_title(clean: &str) -> bool {
    if let Some((before, after)) = clean.split_once("| jitsi meet") {
        let room = before.trim();
        return !room.is_empty() && after.trim().is_empty() && !is_static_page_title(room);
    }
    false
}

fn has_slack_huddle_title(tab: &str, stem: Option<&str>) -> bool {
    if is_static_page_title(tab) {
        return false;
    }
    if stem == Some("slack") {
        tab.contains("huddle")
    } else {
        tab.contains("slack") && tab.contains("huddle")
    }
}

fn has_gather_meeting_title(tab: &str) -> bool {
    tab == "gather"
        || tab.starts_with("gather |")
        || tab.starts_with("gather - ")
        || tab.ends_with("| gather")
        || tab.contains("| gather |")
        || tab.contains("gather.town")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policies::DndContext;

    #[test]
    fn excluded_meeting_processes_cover_system_daemons_and_recorders() {
        for name in [
            "siri",
            "SiriNCService",
            "corespeechd",
            "SpeechRecognition",
            "com.apple.speechrecognitioncore",
            "Dictation",
            "VoiceMemos",
            "com.apple.voicememos",
            "Audacity.exe",
            "GarageBand",
            "Logic Pro",
            "obs",
            "OBS64.EXE",
            "krisp.exe",
            "voicemeeter",
            "voicemeeterpro.exe",
            "voicemeeter8.exe",
            "NVIDIA Broadcast.exe",
            "coreaudiod",
            "audiomxd",
            "pavucontrol",
            "gnome-control-center",
            "pulseaudio",
            "pipewire",
            "wireplumber",
            "easyeffects",
            "pulseeffects",
            "cava",
        ] {
            assert!(
                is_excluded_meeting_process(Some(name)),
                "expected excluded process for {name}"
            );
        }

        for allowed in ["zoom", "Teams.exe", "slack", "chrome", "", "   "] {
            assert!(
                !is_excluded_meeting_process(Some(allowed)),
                "did not expect excluded process for {allowed}"
            );
        }
        assert!(!is_excluded_meeting_process(None));
    }

    #[test]
    fn excluded_virtual_devices_cover_virtual_audio_and_camera_drivers() {
        for device in [
            "BlackHole 2ch",
            "Loopback Audio",
            "Soundflower (64ch)",
            "VB-Cable Virtual Audio",
            "CABLE Output (VB-Audio Virtual Cable)",
            "CABLE Input (VB-Audio Virtual Cable)",
            "Virtual Audio Cable",
            "OBS Virtual Camera",
            "obs-camera",
            "Krisp Microphone",
            "NDI Video",
            "mmhmm Camera",
            "Snap Camera",
            "ZoomAudioDevice",
            "Microsoft Teams Audio",
            "Background Music",
            "Existential Audio",
            "Screaming Bee Audio",
        ] {
            assert!(
                is_excluded_virtual_device(device),
                "expected excluded virtual device for {device}"
            );
        }

        for real_device in [
            "MacBook Pro Microphone",
            "FaceTime HD Camera",
            "Logitech C920",
            "AirPods Pro",
            "",
            "   ",
        ] {
            assert!(
                !is_excluded_virtual_device(real_device),
                "did not expect excluded virtual device for {real_device}"
            );
        }
    }

    #[test]
    fn known_communication_apps_match_verbatim_list() {
        for app in [
            "Zoom.exe",
            "cphost",
            "CptHost.exe",
            "ms-teams.exe",
            "ms-teams_modulehost.exe",
            "Teams.exe",
            "teams-for-linux",
            "webex.exe",
            "CiscoCollabHost.exe",
            "Slack.exe",
            "Discord.exe",
            "DiscordPTB",
            "DiscordCanary.exe",
            "Zalo.exe",
            "Telegram.exe",
            "WhatsApp.exe",
            "Skype.exe",
            "FaceTime",
            "Lark",
            "Feishu.exe",
            "Viber.exe",
            "Signal",
            "Element",
            "GoToMeeting.exe",
            "RingCentral.exe",
            "BlueJeans",
            "Chime.exe",
            "Amazon Chime",
            "LINE.exe",
            "KakaoTalk.exe",
            "WeChat.exe",
            "Messenger",
        ] {
            assert!(
                is_known_communication_app(Some(app)),
                "expected known communication app for {app}"
            );
        }

        for non_comm in [
            "commandline",
            "elemental",
            "signaling",
            "chrome",
            "code",
            "",
            "   ",
        ] {
            assert!(
                !is_known_communication_app(Some(non_comm)),
                "did not expect known communication app for {non_comm}"
            );
        }
        assert!(!is_known_communication_app(None));
    }

    #[test]
    fn active_call_helper_process_matches_cpthost_and_maps_to_zoom() {
        assert_eq!(call_helper_owner_app(Some("cpthost")), Some("zoom"));
        assert_eq!(call_helper_owner_app(Some("CptHost.exe")), Some("zoom"));
        assert_eq!(call_helper_owner_app(Some("  CPTHOST.EXE  ")), Some("zoom"));
        assert_eq!(call_helper_owner_app(Some("zoom")), None);
        assert_eq!(call_helper_owner_app(None), None);

        assert!(is_active_call_helper_process(Some("cpthost")));
        assert!(is_active_call_helper_process(Some("CptHost.exe")));
        assert!(is_active_call_helper_process(Some("  CPTHOST.EXE  ")));
        assert!(!is_active_call_helper_process(Some("zoom")));
        assert!(!is_active_call_helper_process(Some("cphost")));
        assert!(!is_active_call_helper_process(Some("slack")));
        assert!(!is_active_call_helper_process(None));
    }

    #[test]
    fn meeting_window_title_detects_live_sessions_and_rejects_static_pages() {
        for (process, title) in [
            (Some("chrome"), "Meet - abc-defg-hij - Chrome"),
            (Some("chrome"), "(1) Meet - abc-defg-hij - Chrome"),
            (Some("chrome"), "Meet - Docs Review - Chrome"),
            (Some("chrome.exe"), "Meet - Weekly Standup - Google Chrome"),
            (Some("firefox"), "Meet - abc-defg-hij — Mozilla Firefox"),
            (Some("chromium"), "Sprint Review | Google Meet - Chromium"),
            (Some("chrome"), "Zoom Meeting - Chrome"),
            (Some("zoom.exe"), "Zoom Meeting"),
            (Some("chrome"), "Zoom Workplace - Chrome"),
            (
                Some("msedge.exe"),
                "Daily Standup | Microsoft Teams - Microsoft Edge",
            ),
            (
                Some("chrome"),
                "(2) Daily Standup | Microsoft Teams - Google Chrome",
            ),
            (
                Some("msedge"),
                "Q3 Overview | Microsoft Teams - Microsoft Edge",
            ),
            (
                Some("msedge"),
                "Call with Alice | Microsoft Teams - Microsoft Edge",
            ),
            (Some("ms-teams.exe"), "Call with Bob"),
            (Some("ms-teams.exe"), "Cuộc gọi với Minh"),
            (Some("teams.exe"), "Architecture Sync | Microsoft Teams"),
            (Some("brave"), "Slack | Huddle: #engineering - Brave"),
            (Some("chrome"), "Slack | Huddle: #support - Chrome"),
            (Some("slack"), "Huddle - #general"),
            (Some("vivaldi"), "Cisco Webex Meeting - Vivaldi"),
            (Some("vivaldi"), "Design Sync | Cisco Webex - Vivaldi"),
            (Some("webex.exe"), "Cisco Webex Meeting"),
            (Some("opera"), "Team Sync | Jitsi Meet - Opera"),
            (Some("safari"), "Office | Gather - Safari"),
            (Some("arc"), "Gather - Arc"),
            (Some("zen"), "Meet - xyz-abcd-efg - Zen"),
            (Some("waterfox"), "Zoom Meeting - Waterfox"),
        ] {
            assert!(
                is_meeting_window_title(process, title),
                "expected meeting title for ({process:?}, {title:?})"
            );
        }

        for (process, title) in [
            (Some("chrome"), "Google Meet pricing - Chrome"),
            (Some("chrome"), "Google Meet - Pricing - Chrome"),
            (Some("chrome"), "Google Meet - Google Chrome"),
            (Some("firefox"), "Zoom documentation - Firefox"),
            (Some("firefox"), "Zoom Meeting documentation - Firefox"),
            (Some("chrome"), "What's New in Zoom Workplace - Chrome"),
            (Some("zoom.exe"), "Zoom Workplace"),
            (Some("ms-teams.exe"), "Chat | Alice | Microsoft Teams"),
            (Some("ms-teams.exe"), "(1) Chat | Alice | Microsoft Teams"),
            (Some("ms-teams.exe"), "Activity | Microsoft Teams"),
            (Some("ms-teams.exe"), "(99+) Activity | Microsoft Teams"),
            (
                Some("ms-teams.exe"),
                "General | Engineering | Microsoft Teams",
            ),
            (Some("ms-teams.exe"), "Trò chuyện | Alice | Microsoft Teams"),
            (Some("ms-teams.exe"), "(3) Hoạt động | Microsoft Teams"),
            (
                Some("chrome"),
                "Video Conferencing, Meetings, Calling | Microsoft Teams - Chrome",
            ),
            (Some("chrome"), "Microsoft Teams - Chrome"),
            (Some("chrome"), "Rugby huddle strategy - Chrome"),
            (Some("slack"), "Slack | #general | Acme"),
            (Some("chrome"), "How to gather metrics - Chrome"),
            (Some("chrome"), "Jitsi Meet - Chrome"),
            (Some("chrome"), "Jitsi Meet docs - Chrome"),
            (Some("webex.exe"), "Cisco Webex"),
            (Some("vivaldi"), "Cisco Webex - Vivaldi"),
            (Some("chrome"), "Cisco Webex pricing - Chrome"),
            (Some("code"), "Meet - abc-defg-hij - Chrome"),
            (None, "Zoom Meeting"),
            (Some("chrome"), "   "),
        ] {
            assert!(
                !is_meeting_window_title(process, title),
                "did not expect meeting title for ({process:?}, {title:?})"
            );
        }
    }

    #[test]
    fn meeting_context_detects_os_signal_or_helper_process() {
        let os_signal = DndContext {
            meeting_detected: true,
            ..DndContext::default()
        };
        assert!(is_meeting_context(&os_signal));

        let helper_process = DndContext {
            active_process_name: Some("CptHost.exe".to_owned()),
            ..DndContext::default()
        };
        assert!(is_meeting_context(&helper_process));

        let idle_zoom = DndContext {
            active_process_name: Some("Zoom.exe".to_owned()),
            ..DndContext::default()
        };
        assert!(!is_meeting_context(&idle_zoom));
        assert!(!is_meeting_context(&DndContext::default()));
    }

    #[test]
    fn meeting_title_and_helper_invariants() {
        // Non-browser and non-comm processes must always return false regardless of title.
        for proc_name in [
            None,
            Some(""),
            Some("   "),
            Some("code"),
            Some("notes.exe"),
            Some("obs64"),
        ] {
            for title in [
                "Meet - abc-defg-hij - Chrome",
                "Zoom Meeting",
                "Call with Alice | Microsoft Teams",
                "Slack | Huddle: #eng",
            ] {
                assert!(!is_meeting_window_title(proc_name, title));
            }
        }

        // Blank titles always return false even for browsers/comm apps.
        for proc_name in BROWSER_PROCESSES
            .iter()
            .chain(KNOWN_COMMUNICATION_APPS.iter())
        {
            for blank in ["", " ", "\t\n"] {
                assert!(!is_meeting_window_title(Some(proc_name), blank));
            }
        }

        // Case, whitespace, and .exe suffix invariance for call helpers and exclusions.
        for (base, expected_owner, expected_excluded) in [
            ("cpthost", Some("zoom"), false),
            ("zoom", None, false),
            ("obs64", None, true),
            ("audacity", None, true),
            ("pipewire", None, true),
        ] {
            let mangled = format!("  {}.EXE  ", base.to_uppercase());
            assert_eq!(call_helper_owner_app(Some(base)), expected_owner);
            assert_eq!(call_helper_owner_app(Some(&mangled)), expected_owner);
            assert_eq!(
                is_active_call_helper_process(Some(base)),
                expected_owner.is_some()
            );
            assert_eq!(
                is_active_call_helper_process(Some(&mangled)),
                expected_owner.is_some()
            );
            assert_eq!(is_excluded_meeting_process(Some(base)), expected_excluded);
            assert_eq!(
                is_excluded_meeting_process(Some(&mangled)),
                expected_excluded
            );
        }

        for (proc_base, lower_title, upper_title) in [
            (
                "chrome",
                "Meet - abc-defg-hij - Google Chrome",
                "  MEET - abc-defg-hij - GOOGLE CHROME ",
            ),
            (
                "msedge",
                "Daily Standup | Microsoft Teams - Microsoft Edge",
                "  DAILY STANDUP | MICROSOFT TEAMS - MICROSOFT EDGE ",
            ),
            ("zoom", "Zoom Meeting", "  ZOOM MEETING "),
        ] {
            let proc_mangled = format!("  {}.EXE ", proc_base.to_uppercase());
            assert!(is_meeting_window_title(Some(proc_base), lower_title));
            assert!(is_meeting_window_title(Some(&proc_mangled), upper_title));
        }
    }
}

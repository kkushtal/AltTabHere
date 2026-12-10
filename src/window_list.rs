//! Finds the switchable windows on one monitor and brings one of them to the front.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{w, BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    IsWindowEnabled, SendInput, INPUT, INPUT_MOUSE,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum AppIcon {
    /// Owned by the other app, must not be destroyed here.
    Shared(HICON),
    Owned(HBITMAP),
}

impl Drop for AppIcon {
    fn drop(&mut self) {
        if let AppIcon::Owned(bitmap) = self {
            unsafe {
                let _ = DeleteObject((*bitmap).into());
            }
        }
    }
}

/// One entry in the switcher: a lone window, or a detected Snap group whose
/// member windows are hidden from the top-level list.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// MRU order; `windows[0]` is the group leader.
    pub windows: Vec<HWND>,
}

impl Entry {
    pub fn leader(&self) -> HWND {
        self.windows[0]
    }

    pub fn is_group(&self) -> bool {
        self.windows.len() > 1
    }
}

pub fn title(hwnd: HWND) -> Vec<u16> {
    let mut buffer = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    buffer[..len as usize].to_vec()
}

fn ex_style(hwnd: HWND) -> WINDOW_EX_STYLE {
    WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32)
}

/// Hidden by DWM: suspended store apps and windows on other virtual desktops.
fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4).is_ok()
            && cloaked != 0
    }
}

/// A window that can be shown in the list by itself.
fn is_listable(hwnd: HWND) -> bool {
    let style = ex_style(hwnd);
    let hidden_style = style.contains(WS_EX_TOOLWINDOW) || style.contains(WS_EX_NOACTIVATE);
    let shown = unsafe { IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 };
    shown && (style.contains(WS_EX_APPWINDOW) || !hidden_style)
}

/// An app's main window and its dialogs share one entry: the last active one that can be
/// listed, so a floating palette does not hide its app.
fn represents_owner_group(hwnd: HWND) -> bool {
    unsafe {
        let owner = GetAncestor(hwnd, GA_ROOTOWNER);
        let popup = GetLastActivePopup(owner);
        let entry = if is_listable(popup) { popup } else { owner };
        entry == hwnd
    }
}

fn is_switchable(hwnd: HWND) -> bool {
    is_listable(hwnd)
        && (ex_style(hwnd).contains(WS_EX_APPWINDOW) || represents_owner_group(hwnd))
        && !is_cloaked(hwnd)
        && !is_launcher(hwnd)
}

/// Startup splashes of 1C and EDT look like normal windows but give the focus
/// back at once, so selecting them does nothing.
fn is_launcher(hwnd: HWND) -> bool {
    let mut class = [0u16; 64];
    let length = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
    let class = String::from_utf16_lossy(&class[..length]);
    let title = String::from_utf16_lossy(&title(hwnd));
    class == "V8TopLevelFrameTaxiStarter"
        || (class == "SWT_Window0" && title.ends_with(" Запуск"))
}

struct Search {
    monitor: HMONITOR,
    found: Vec<HWND>,
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam.0 as *mut Search);
    // For minimized windows this uses the position they will be restored to.
    // A window that sits far off screen is shown on every monitor, so it can
    // be selected and moved back into view.
    let rect = visible_rect(hwnd);
    if (MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) == search.monitor || is_offscreen(&rect))
        && is_switchable(hwnd)
    {
        search.found.push(hwnd);
    }
    true.into()
}

fn rank(focused: bool, minimized: bool, topmost: bool, previous: bool) -> u8 {
    match (focused, minimized, topmost, previous) {
        (true, ..) => 0,
        (_, true, ..) => 4,
        (_, _, false, _) => 2,
        // So that Alt+Tab can go back and forth with an always-on-top window.
        (_, _, true, true) => 1,
        (_, _, true, false) => 3,
    }
}

fn root_owner(hwnd: HWND) -> HWND {
    unsafe { GetAncestor(hwnd, GA_ROOTOWNER) }
}

/// Windows on `monitor`, most recently used first, with detected Snap groups
/// collapsed into one entry. Members of a group never appear as separate
/// entries. The bool tells whether the first entry already has focus.
pub fn on_monitor(monitor: HMONITOR, previous: HWND) -> (Vec<Entry>, bool) {
    let mut search = Search { monitor, found: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut search as *mut _ as isize));
    }
    let foreground = unsafe { GetForegroundWindow() };
    let mut found = search.found;
    // A window that reports itself shown but sits far off screen is dead for
    // switching: it cannot be seen and most apps refuse to be moved there. Try
    // to bring movable ones back, and hide the hopeless ones (self-defending
    // apps such as Kaspersky keep their window at -32000).
    found.retain(|&hwnd| {
        let rect = visible_rect(hwnd);
        if !is_offscreen(&rect) {
            return true;
        }
        rescue(hwnd, monitor);
        let after = visible_rect(hwnd);
        let recovered = !is_offscreen(&after);
        diag(&format!(
            "offscreen {hwnd:?} before={rect:?} after={after:?} recovered={recovered}"
        ));
        recovered
    });
    // Z-order is recency order, except that always-on-top windows are always first.
    found.sort_by_key(|&hwnd| {
        rank(
            hwnd == foreground,
            unsafe { IsIconic(hwnd).as_bool() },
            ex_style(hwnd).contains(WS_EX_TOPMOST),
            hwnd == previous,
        )
    });

    let work = work_area(monitor);
    let debug_rects: Vec<RECT> = found.iter().map(|&hwnd| visible_rect(hwnd)).collect();

    // The taskbar says which apps participate in a Windows Snap group. A
    // tiled layout alone is not a group: geometry used to merge unrelated
    // windows (for example a 2/3 browser + 1/3 OpenCode with a 3-column
    // Explorer/Telegram/OpenCode layout). Use geometry only when the taskbar
    // snapshot is unavailable.
    let taskbar = crate::taskbar_groups::entries();
    let taskbar_ready = !taskbar.is_empty();
    let group_labels = taskbar.iter().filter(|entry| entry.has_group).count();

    let app_names: Vec<String> = found
        .iter()
        .map(|&hwnd| {
            let mut process_id = 0u32;
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut process_id));
            }
            process_base_name(process_id)
        })
        .collect();

    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut group_windows: Vec<usize> = Vec::new();
    let mut groups_source = "geometry";

    if taskbar_ready {
        groups_source = "taskbar";
        for (index, base) in app_names.iter().enumerate() {
            if base.is_empty() {
                continue;
            }
            if taskbar.iter().any(|entry| {
                entry.has_group
                    && (entry.id.contains(base.as_str()) || entry.name.contains(base.as_str()))
            }) {
                group_windows.push(index);
            }
        }

        if group_windows.len() >= 2 {
            let participants: Vec<usize> = group_windows
                .iter()
                .map(|&index| found[index].0 as usize)
                .collect();
            let cache = GROUP_CACHE.get_or_init(|| Mutex::new(None));
            let cached = cache.lock().ok().and_then(|slot| slot.clone());
            let groups_hwnd = if let Some((cached_set, cached_labels, cached_groups)) = cached {
                if cached_labels == group_labels
                    && same_window_set(&cached_set, &participants)
                {
                    cached_groups
                } else {
                    let computed = compute_groups_hwnd(
                        &debug_rects,
                        work,
                        &group_windows,
                        &found,
                        &app_names,
                    );
                    if let Ok(mut slot) = cache.lock() {
                        *slot = Some((participants.clone(), group_labels, computed.clone()));
                    }
                    computed
                }
            } else {
                let computed = compute_groups_hwnd(
                    &debug_rects,
                    work,
                    &group_windows,
                    &found,
                    &app_names,
                );
                if let Ok(mut slot) = cache.lock() {
                    *slot = Some((participants.clone(), group_labels, computed.clone()));
                }
                computed
            };

            for group in groups_hwnd {
                let indices: Vec<usize> = group
                    .iter()
                    .filter_map(|&handle| {
                        found
                            .iter()
                            .position(|&window| window.0 as usize == handle)
                    })
                    .collect();
                if indices.len() >= 2 {
                    groups.push(indices);
                }
            }
            groups.sort_by_key(|group| group[0]);

            if groups.is_empty() && group_windows.len() <= 4 {
                // A persisted group that no longer tiles the work area: keep
                // the taskbar-confirmed members together.
                groups.push(group_windows.clone());
            }
        }
    } else {
        groups = detect_groups_from_rects(&debug_rects, work);
    }

    if let Ok(mut file) = std::fs::File::create(std::env::temp_dir().join("alttabhere-debug.txt")) {
        use std::io::Write;
        let _ = writeln!(
            file,
            "source={groups_source} taskbar_ready={taskbar_ready} labels={group_labels} work={work:?}"
        );
        for (index, &hwnd) in found.iter().enumerate() {
            let _ = writeln!(file, "{index}: {hwnd:?} {:?}", debug_rects[index]);
        }
        let _ = writeln!(file, "group_windows={group_windows:?} groups={groups:?}");
    }
    let mut group_of = vec![usize::MAX; found.len()];
    for (index, group) in groups.iter().enumerate() {
        for &member in group {
            group_of[member] = index;
        }
    }

    let mut entries = Vec::new();
    for (index, &hwnd) in found.iter().enumerate() {
        let group = group_of[index];
        if group == usize::MAX {
            entries.push(Entry { windows: vec![hwnd] });
        } else if groups[group][0] == index {
            let windows = groups[group].iter().map(|&member| found[member]).collect();
            entries.push(Entry { windows });
        }
    }

    // Focus can be on an unlisted popup of the first entry, or on nothing for a moment while
    // Windows changes the active window.
    let focused = foreground.is_invalid()
        || entries.first().is_some_and(|entry| {
            entry
                .windows
                .iter()
                .any(|&hwnd| root_owner(hwnd) == root_owner(foreground))
        });
    (entries, focused)
}

/// Chooses a disjoint set of valid Snap layouts among the taskbar-confirmed
/// participants. Overlapping layouts are possible (a 2/3 window can pair with
/// either 1/3 window), so prefer the layout containing the most recent window
/// (the focused one) and then the layout with the most recent members.
fn distinct_apps(apps: &[String], combo: &[usize]) -> bool {
    for (position, &left) in combo.iter().enumerate() {
        for &right in &combo[position + 1..] {
            let left = &apps[left];
            let right = &apps[right];
            if !left.is_empty() && left == right {
                return false;
            }
        }
    }
    true
}

fn best_partition(
    rects: &[RECT],
    work: RECT,
    participants: &[usize],
    apps: &[String],
    focus: usize,
) -> Vec<Vec<usize>> {
    if participants.len() < 2 {
        return Vec::new();
    }
    if participants.len() > 8 {
        return detect_groups_from_rects(rects, work);
    }

    let mut combos: Vec<Vec<usize>> = Vec::new();
    for size in [4usize, 3, 2] {
        if participants.len() < size {
            continue;
        }
        for_each_combo(participants.len(), size, 0, &mut Vec::new(), &mut |local| {
            let global: Vec<usize> = local.iter().map(|&index| participants[index]).collect();
            // Taskbar-confirmed groups may be slightly shifted after a resize,
            // so allow a wider margin than pure geometry. One window per app:
            // a second Telegram/Explorer window is not part of the group.
            if distinct_apps(apps, &global)
                && complete_group_with(rects, work, &global, 40, 20)
            {
                combos.push(global);
            }
        });
    }
    if combos.is_empty() {
        return Vec::new();
    }
    combos.sort_by(|a, b| b.len().cmp(&a.len()).then(a[0].cmp(&b[0])));

    let mut used = vec![false; rects.len()];
    let mut selected = Vec::new();
    let mut best = Vec::new();
    let mut best_score = (0usize, i64::MIN, i64::MIN);
    partition_search(
        0,
        &combos,
        &mut used,
        &mut selected,
        focus,
        &mut best,
        &mut best_score,
    );
    best.sort_by_key(|group| group[0]);
    best
}

fn partition_search(
    position: usize,
    combos: &[Vec<usize>],
    used: &mut [bool],
    selected: &mut Vec<Vec<usize>>,
    focus: usize,
    best: &mut Vec<Vec<usize>>,
    best_score: &mut (usize, i64, i64),
) {
    let coverage: usize = selected.iter().map(Vec::len).sum();
    let primary = selected
        .iter()
        .find(|group| group.contains(&focus))
        .or_else(|| selected.iter().min_by_key(|group| group[0]));
    let primary_sum = primary
        .map(|group| group.iter().map(|&index| index as i64).sum::<i64>())
        .unwrap_or(i64::MAX);
    let total_sum: i64 = selected
        .iter()
        .flat_map(|group| group.iter())
        .map(|&index| index as i64)
        .sum();
    let score = (coverage, -primary_sum, -total_sum);
    if score > *best_score {
        *best_score = score;
        *best = selected.clone();
    }

    for index in position..combos.len() {
        if combos[index].iter().any(|&window| used[window]) {
            continue;
        }
        for &window in &combos[index] {
            used[window] = true;
        }
        selected.push(combos[index].clone());
        partition_search(
            index + 1,
            combos,
            used,
            selected,
            focus,
            best,
            best_score,
        );
        selected.pop();
        for &window in &combos[index] {
            used[window] = false;
        }
    }
}

/// The chosen partition is stable while the taskbar participants do not change,
/// so focusing another group does not flip the layout to the overlapping one.
static GROUP_CACHE: OnceLock<Mutex<Option<(Vec<usize>, usize, Vec<Vec<usize>>)>>> =
    OnceLock::new();

fn same_window_set(left: &[usize], right: &[usize]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut left = left.to_vec();
    let mut right = right.to_vec();
    left.sort_unstable();
    right.sort_unstable();
    left == right
}

fn compute_groups_hwnd(
    rects: &[RECT],
    work: RECT,
    group_windows: &[usize],
    found: &[HWND],
    apps: &[String],
) -> Vec<Vec<usize>> {
    best_partition(rects, work, group_windows, apps, 0)
        .into_iter()
        .map(|group| {
            group
                .into_iter()
                .map(|index| found[index].0 as usize)
                .collect()
        })
        .collect()
}

fn process_base_name(process_id: u32) -> String {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) else {
            return String::new();
        };
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(process);
        if result.is_err() {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buffer[..size as usize]);
        let base = path.rsplit(['\\', '/']).next().unwrap_or(&path);
        let base = base.split('.').next().unwrap_or(base);
        base.to_lowercase()
    }
}

fn work_area(monitor: HMONITOR) -> RECT {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    info.rcWork
}

/// Visible frame of a window, without the invisible DWM resize border. Minimized
/// windows use their restored position so a minimized group member is still found.
pub fn visible_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let mut placement = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(hwnd, &mut placement).is_ok() {
                rect = placement.rcNormalPosition;
            }
            if rect.right <= rect.left || rect.bottom <= rect.top {
                let _ = GetWindowRect(hwnd, &mut rect);
            }
        } else if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
        {
            let _ = GetWindowRect(hwnd, &mut rect);
        }
    }
    rect
}

fn rect_area(rect: &RECT) -> i64 {
    (rect.right - rect.left).max(0) as i64 * (rect.bottom - rect.top).max(0) as i64
}

fn near(a: i32, b: i32, tolerance: i32) -> bool {
    (a - b).abs() <= tolerance
}

fn overlap(a0: i32, a1: i32, b0: i32, b1: i32) -> i32 {
    (a1.min(b1) - a0.max(b0)).max(0)
}

/// Two visible frames share an edge (snapped neighbours overlap it, so allow a
/// few pixels).
fn touches_with(a: &RECT, b: &RECT, tolerance: i32) -> bool {
    let vertical = (near(a.right, b.left, tolerance) || near(a.left, b.right, tolerance))
        && overlap(a.top, a.bottom, b.top, b.bottom) > 20;
    let horizontal = (near(a.bottom, b.top, tolerance) || near(a.top, b.bottom, tolerance))
        && overlap(a.left, a.right, b.left, b.right) > 20;
    vertical || horizontal
}

fn connected_with(rects: &[RECT], combo: &[usize], tolerance: i32) -> bool {
    let mut seen = vec![false; combo.len()];
    let mut stack = vec![0usize];
    seen[0] = true;
    while let Some(current) = stack.pop() {
        for next in 0..combo.len() {
            if !seen[next]
                && touches_with(
                    &rects[combo[current]],
                    &rects[combo[next]],
                    tolerance,
                )
            {
                seen[next] = true;
                stack.push(next);
            }
        }
    }
    seen.into_iter().all(|value| value)
}

/// A combo is a Snap group when its windows are connected, lie on the monitor's
/// work area and tile it without holes or significant overlaps.
fn complete_group_with(
    rects: &[RECT],
    work: RECT,
    combo: &[usize],
    tolerance: i32,
    area_scale: i64,
) -> bool {
    if !connected_with(rects, combo, tolerance) {
        return false;
    }

    let mut union = rects[combo[0]];
    let mut sum = 0i64;
    for &index in combo {
        let rect = rects[index];
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return false;
        }
        if rect.left < work.left - tolerance
            || rect.top < work.top - tolerance
            || rect.right > work.right + tolerance
            || rect.bottom > work.bottom + tolerance
        {
            return false;
        }
        union.left = union.left.min(rect.left);
        union.top = union.top.min(rect.top);
        union.right = union.right.max(rect.right);
        union.bottom = union.bottom.max(rect.bottom);
        sum += rect_area(&rect);
    }

    if !near(union.left, work.left, tolerance)
        || !near(union.top, work.top, tolerance)
        || !near(union.right, work.right, tolerance)
        || !near(union.bottom, work.bottom, tolerance)
    {
        return false;
    }

    let union_area = rect_area(&union);
    union_area > 0 && (sum - union_area).abs() * area_scale <= union_area
}

fn complete_group(rects: &[RECT], work: RECT, combo: &[usize]) -> bool {
    complete_group_with(rects, work, combo, 12, 300)
}

fn for_each_combo(
    count: usize,
    size: usize,
    start: usize,
    current: &mut Vec<usize>,
    visit: &mut impl FnMut(&[usize]),
) {
    if current.len() == size {
        visit(current);
        return;
    }
    for index in start..count {
        current.push(index);
        for_each_combo(count, size, index + 1, current, visit);
        current.pop();
    }
}

/// Finds disjoint Snap groups among `rects`, largest first. Returns indices into
/// `rects`; every group is sorted ascending, so index 0 is the MRU leader.
fn detect_groups_from_rects(rects: &[RECT], work: RECT) -> Vec<Vec<usize>> {
    let count = rects.len();
    let mut used = vec![false; count];
    let mut groups = Vec::new();

    for size in [4usize, 3, 2] {
        if count < size {
            continue;
        }
        for_each_combo(count, size, 0, &mut Vec::new(), &mut |combo| {
            if combo.iter().any(|&index| used[index]) {
                return;
            }
            if complete_group(rects, work, combo) {
                for &index in combo {
                    used[index] = true;
                }
                let mut group = combo.to_vec();
                group.sort_unstable();
                groups.push(group);
            }
        });
    }

    groups.sort_by_key(|group| group[0]);
    groups
}

/// Bounding rect of an entry: the window itself, or the whole Snap layout.
pub fn entry_rect(entry: &Entry) -> RECT {
    let mut rect = visible_rect(entry.windows[0]);
    for &hwnd in &entry.windows[1..] {
        let other = visible_rect(hwnd);
        rect.left = rect.left.min(other.left);
        rect.top = rect.top.min(other.top);
        rect.right = rect.right.max(other.right);
        rect.bottom = rect.bottom.max(other.bottom);
    }
    rect
}

pub fn entry_aspect(entry: &Entry) -> f32 {
    let rect = entry_rect(entry);
    (rect.right - rect.left).max(1) as f32 / (rect.bottom - rect.top).max(1) as f32
}

/// Windows of slow apps must not delay the overlay: `budget` limits the time spent asking them.
pub fn icon(hwnd: HWND, size: i32, budget: &mut Duration) -> Option<AppIcon> {
    let mut class = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
    if class[..len] == *unsafe { w!("ApplicationFrameWindow").as_wide() } {
        if let Ok(bitmap) = store_app_icon(hwnd, size) {
            return Some(AppIcon::Owned(bitmap));
        }
    }
    unsafe {
        for kind in [ICON_BIG, ICON_SMALL2] {
            if budget.is_zero() {
                break;
            }
            let started = Instant::now();
            let mut result = 0usize;
            let answered = SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(kind as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                20,
                Some(&mut result),
            );
            *budget = budget.saturating_sub(started.elapsed());
            if result != 0 {
                return Some(AppIcon::Shared(HICON(result as *mut _)));
            }
            if answered.0 == 0 {
                break;
            }
        }
        for index in [GCLP_HICON, GCLP_HICONSM] {
            let handle = GetClassLongPtrW(hwnd, index);
            if handle != 0 {
                return Some(AppIcon::Shared(HICON(handle as *mut _)));
            }
        }
    }
    None
}

/// Store apps do not expose a window icon; it comes from their Start menu entry.
fn store_app_icon(hwnd: HWND, size: i32) -> windows::core::Result<HBITMAP> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd)?;
        let id = store.GetValue(&PKEY_AppUserModel_ID)?.to_string();
        if id.is_empty() {
            return Err(E_FAIL.into());
        }
        let path = HSTRING::from(format!("shell:AppsFolder\\{id}"));
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None)?;
        item.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY)
    }
}

/// Temporary diagnostic log for the switch path. Remove before the final build.
pub fn diag(line: &str) {
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::env::temp_dir().join("alttabhere-switch.txt"))
    {
        let _ = writeln!(file, "{line}");
    }
}

pub fn activate(mut hwnd: HWND, monitor: HMONITOR) {
    unsafe {
        rescue(hwnd, monitor);
        // A window blocked by its own dialog cannot be used; go to the dialog.
        let popup = GetLastActivePopup(hwnd);
        if !IsWindowEnabled(hwnd).as_bool()
            && IsWindowVisible(popup).as_bool()
            && IsWindowEnabled(popup).as_bool()
        {
            hwnd = popup;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }

        // Attach to both the current foreground thread and the target thread.
        // This is what lets a separate process change the foreground even for
        // Qt/Electron windows that otherwise refuse SetForegroundWindow.
        let foreground = GetForegroundWindow();
        let foreground_thread = GetWindowThreadProcessId(foreground, None);
        let target_thread = GetWindowThreadProcessId(hwnd, None);
        let current_thread = GetCurrentThreadId();
        if foreground_thread != current_thread {
            let _ = AttachThreadInput(current_thread, foreground_thread, true);
        }
        if target_thread != current_thread && target_thread != foreground_thread {
            let _ = AttachThreadInput(current_thread, target_thread, true);
        }

        // Windows only lets the process that produced the last input change the
        // foreground window; an empty mouse event qualifies us.
        let input = [INPUT { r#type: INPUT_MOUSE, ..Default::default() }];
        SendInput(&input, size_of::<INPUT>() as i32);
        let set = SetForegroundWindow(hwnd).as_bool();
        let mut fallback = false;
        if !set {
            SwitchToThisWindow(hwnd, true);
            fallback = true;
        }
        diag(&format!(
            "activate hwnd={hwnd:?} \"{}\" set_fg={set} fallback={fallback} fg_after={:?}",
            String::from_utf16_lossy(&title(hwnd)),
            GetForegroundWindow()
        ));

        if target_thread != current_thread && target_thread != foreground_thread {
            let _ = AttachThreadInput(current_thread, target_thread, false);
        }
        if foreground_thread != current_thread {
            let _ = AttachThreadInput(current_thread, foreground_thread, false);
        }
    }
}

/// A window can end up far off screen (the classic -32000 rect) while it still
/// reports itself as shown. Such a window cannot be seen or used; move it back
/// onto the monitor and un-minimize it before activating.
fn is_offscreen(rect: &RECT) -> bool {
    rect.left <= -30000 || rect.top <= -30000 || rect.right >= 30000 || rect.bottom >= 30000
}

pub fn rescue(hwnd: HWND, monitor: HMONITOR) {
    let rect = visible_rect(hwnd);
    if !is_offscreen(&rect) && !unsafe { IsIconic(hwnd).as_bool() } {
        return;
    }
    unsafe {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let work = info.rcWork;
            let width = (rect.right - rect.left).clamp(300, work.right - work.left);
            let height = (rect.bottom - rect.top).clamp(200, work.bottom - work.top);
            let x = work.left + ((work.right - work.left) - width).max(0) / 2;
            let y = work.top + ((work.bottom - work.top) - height).max(0) / 2;
            let _ = SetWindowPos(
                hwnd,
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
    }
}

/// Activates an entry. For a Snap group every minimized member is restored,
/// the whole group is raised above floating windows, and the most recent open
/// member gets the foreground. Raising only the leader left the other member
/// under a floating window, which looked like "the group did not switch".
pub fn activate_entry(entry: &Entry, monitor: HMONITOR) {
    unsafe {
        for &hwnd in &entry.windows {
            if IsWindow(Some(hwnd)).as_bool() && IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            rescue(hwnd, monitor);
        }
    }
    // A background process cannot change the z-order of another app's window
    // with SetWindowPos, but a window may pass through the topmost band and
    // back. That raises it without touching the focus, so the whole group comes
    // up in one pass and the focus changes only once, to the leader.
    for &hwnd in entry.windows.iter().rev() {
        if hwnd == entry.leader() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            continue;
        }
        rescue(hwnd, monitor);
        if !raise_without_focus(hwnd) {
            activate(hwnd, monitor);
        }
    }
    activate(entry.leader(), monitor);
}

/// Puts the window on top of the normal band by moving it through the topmost
/// band. Returns false when Windows refused, so the caller can fall back to a
/// focus change. Windows that are always on top already stay above the rest.
fn raise_without_focus(hwnd: HWND) -> bool {
    if ex_style(hwnd).contains(WS_EX_TOPMOST) {
        return true;
    }
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    unsafe {
        if let Err(error) = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) {
            diag(&format!("raise_topmost_failed {hwnd:?} {error:?}"));
            return false;
        }
        if let Err(error) = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags) {
            diag(&format!("raise_notopmost_failed {hwnd:?} {error:?}"));
            return false;
        }
    }
    diag(&format!("raised_without_focus {hwnd:?}"));
    true
}

#[cfg(test)]
mod tests {
    use super::{best_partition, detect_groups_from_rects, rank};
    use windows::Win32::Foundation::RECT;

    const WORK: RECT = RECT { left: 0, top: 0, right: 1000, bottom: 800 };

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    #[test]
    fn side_by_side_halves_form_one_group() {
        let rects = [rect(0, 0, 500, 800), rect(500, 0, 1000, 800)];
        assert_eq!(detect_groups_from_rects(&rects, WORK), vec![vec![0, 1]]);
    }

    #[test]
    fn stacked_halves_form_one_group() {
        let rects = [rect(0, 0, 1000, 400), rect(0, 400, 1000, 800)];
        assert_eq!(detect_groups_from_rects(&rects, WORK), vec![vec![0, 1]]);
    }

    #[test]
    fn three_columns_form_one_group() {
        let rects = [
            rect(0, 0, 333, 800),
            rect(333, 0, 666, 800),
            rect(666, 0, 1000, 800),
        ];
        assert_eq!(detect_groups_from_rects(&rects, WORK), vec![vec![0, 1, 2]]);
    }

    #[test]
    fn four_quadrants_form_one_group() {
        let rects = [
            rect(0, 0, 500, 400),
            rect(500, 0, 1000, 400),
            rect(0, 400, 500, 800),
            rect(500, 400, 1000, 800),
        ];
        assert_eq!(detect_groups_from_rects(&rects, WORK), vec![vec![0, 1, 2, 3]]);
    }

    #[test]
    fn a_gap_breaks_the_group() {
        let rects = [rect(0, 0, 500, 800), rect(520, 0, 1000, 800)];
        assert!(detect_groups_from_rects(&rects, WORK).is_empty());
    }

    #[test]
    fn partial_coverage_is_not_a_group() {
        let rects = [rect(0, 0, 500, 400), rect(500, 0, 1000, 400)];
        assert!(detect_groups_from_rects(&rects, WORK).is_empty());
    }

    #[test]
    fn one_maximized_window_is_not_a_group() {
        let rects = [rect(0, 0, 1000, 800)];
        assert!(detect_groups_from_rects(&rects, WORK).is_empty());
    }

    #[test]
    fn overlapping_windows_are_not_a_group() {
        let rects = [rect(0, 0, 600, 800), rect(400, 0, 1000, 800)];
        assert!(detect_groups_from_rects(&rects, WORK).is_empty());
    }

    #[test]
    fn overlapping_pair_and_triple_prefers_active_layout() {
        let rects = [
            rect(1707, 0, 2560, 1552),
            rect(853, 0, 1707, 1552),
            rect(0, 0, 1707, 1552),
            rect(0, 0, 853, 1552),
            rect(1707, 0, 2560, 1552),
        ];
        let work = rect(0, 0, 2560, 1552);
        let apps = ["opencode", "telegram", "chrome", "explorer", "max"].map(String::from);
        let groups = best_partition(&rects, work, &[0, 1, 2, 3, 4], &apps, 0);
        assert_eq!(groups, vec![vec![0, 2], vec![1, 3, 4]]);
    }

    #[test]
    fn two_windows_of_one_app_are_not_put_in_one_group() {
        let rects = [rect(0, 0, 500, 800), rect(500, 0, 1000, 800)];
        let apps = ["telegram".to_string(), "telegram".to_string()];
        let groups = best_partition(&rects, WORK, &[0, 1], &apps, 0);
        assert!(groups.is_empty());
    }

    #[test]
    fn order_is_focused_normal_topmost_minimized() {
        let focused = rank(true, false, false, false);
        let normal = rank(false, false, false, false);
        let topmost = rank(false, false, true, false);
        let minimized = rank(false, true, false, false);
        assert!(focused < normal && normal < topmost && topmost < minimized);
        // A focused always-on-top window is first; one just left comes right after it.
        assert_eq!(rank(true, false, true, true), focused);
        let just_left = rank(false, false, true, true);
        assert!(focused < just_left && just_left < normal);
    }
}

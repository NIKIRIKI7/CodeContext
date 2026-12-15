//! Изолированный аллокационный тест (`dhat`) горячих путей `crates/ui`.
//!
//! `dhat::Alloc` — глобальный аллокатор, поэтому статистика собирается по всему процессу.
//! Этот тест живёт в отдельном тест-бинаре, чтобы параллельные интеграционные и
//! property-based тесты `ui_state_and_projections` не добавляли чужих аллокаций.
//!
//! Запуск в релизном профиле:
//! `cargo test --release --package ui --test ui_allocations -- --nocapture`

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

use std::path::PathBuf;

use core::system::ports::hotkey::HotkeyShortcut;
use core::system::ports::ipc::{IpcCommand, MAX_IPC_FRAME_BYTES, encode_ipc_frame};
use ui::shared::containers::virtual_text::VirtualTextBuffer;

#[test]
fn dhat_zero_heap_allocations_during_virtual_text_and_hotkey_ipc_hot_paths() {
    let line = "pub fn compute_fast(v: u64) -> u64 { v.wrapping_mul(0x517cc1b727220a95) }\n";
    let four_mb_text = line.repeat(56_000);
    let buffer = VirtualTextBuffer::new(four_mb_text);
    assert_eq!(buffer.line_count(), 56_001);

    let ipc_cmd = IpcCommand::OpenProjectAndFocus {
        project_root: PathBuf::from("/workspace/CodeContext/crates/core"),
    };
    let mut stack_frame = [0_u8; MAX_IPC_FRAME_BYTES];

    let _profiler = dhat::Profiler::builder().testing().build();

    let mut total_chars_rendered = 0_usize;
    for start_row in [0_usize, 25_000, 55_900] {
        for row_idx in start_row..(start_row + 80) {
            let (slice, _clamped) = buffer.display_line(row_idx);
            total_chars_rendered += slice.len();
        }
    }
    assert!(total_chars_rendered > 10_000);

    for raw_hk in ["Ctrl+Shift+C", "cmdorctrl + alt + f12", "Super+Shift+KeyP"] {
        let parsed = HotkeyShortcut::parse(raw_hk).unwrap();
        assert!(!parsed.modifiers.is_empty());
    }

    let frame_len = encode_ipc_frame(&ipc_cmd, &mut stack_frame).unwrap();
    assert!(frame_len > 6);

    let stats = dhat::HeapStats::get();
    dhat::assert_eq!(stats.total_blocks, 0);
    dhat::assert_eq!(stats.total_bytes, 0);
}

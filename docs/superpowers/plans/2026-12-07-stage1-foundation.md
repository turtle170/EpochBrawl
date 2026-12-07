# Stage 1: Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (native execution) task by task.

**Goal:** Rust renders a 3D scene into a GPU texture that an Avalonia window shows, with input reaching Rust.

**Architecture:** A `cdylib` Rust engine exposes a small C ABI. The Avalonia app creates the engine, asks it for shared surfaces, imports them through `ICompositionGpuInterop`, and drives frames from the compositor.

**Tech Stack:** Rust (wgpu 31), .NET 11, Avalonia 12.2.1.

**Spec:** `docs/superpowers/specs/2026-12-07-epochbrawl-design.md`

## Global Constraints
- Free to build and publish. Code Apache-2.0, assets all rights reserved.
- Anonymous: no names, emails or home paths in committed files; repo-local git identity "Anonymous".
- No outbound network calls from the app. No telemetry.
- macOS and Windows only.
- A Rust panic never crosses the C boundary.
- Bindings are hand-written `LibraryImport` while the surface is small (no generator).

## Review Focus
- Window resize or zero size: surfaces are recreated, no crash.
- Compositor without GPU interop (software rendering): fall back to copied frames, with a message in the log.
- Null or stale engine handle passed over the ABI: error code, no crash.
- Library missing next to the app: clear error text, not a raw exception.
- Closing the window mid-frame: no use of a destroyed surface.

---

### Task 1: Repository, licences, anonymity
**Files:** `.gitignore`, `LICENSE`, `NOTICE`, `ASSETS-LICENSE.md`, `README.md`
- [ ] `git init`; set `user.name Anonymous`, a `.invalid` email and `commit.gpgsign false` locally.
- [ ] Ignore `.mcp.json`, `.claude/`, `Vault/`, `Reference/`, `.superpowers/`, build output.
- [ ] Check: `git log --format='%an <%ae>'` shows only Anonymous after the first commit.

### Task 2: Engine renders headless
**Files:** `Cargo.toml`, `engine/Cargo.toml`, `engine/src/lib.rs`, `engine/src/ffi.rs`, `engine/src/render.rs`
**Produces:** `eb_create() -> *mut Engine`, `eb_destroy(e)`, `eb_resize(e, w, h) -> i32`, `eb_render_rgba(e, dt, out, len) -> i32`, `eb_pointer(e, x, y, kind) -> i32`. 0 is success.
- [ ] Test: rendering 64x64 yields a non-uniform image; a null handle returns an error code.
- [ ] Implement with wgpu offscreen target and readback.
- [ ] `cargo test` passes.

### Task 3: Shared surface on macOS
**Files:** `engine/src/share_mac.rs`, `app/EpochBrawl.csproj`, `app/Program.cs`, `app/Native.cs`, `app/GameView.cs`
**Produces:** `eb_shared_frame(e, dt, out: *mut SharedFrame) -> i32` where `SharedFrame { surface: *mut c_void, event: *mut c_void, value: u64, width: u32, height: u32 }`.
- [ ] IOSurface-backed Metal texture created from wgpu's own device, wrapped with `create_texture_from_hal`.
- [ ] Avalonia imports `IOSurfaceRef` and `MetalSharedEvent`; falls back to `eb_render_rgba` when interop is unavailable.
- [ ] Check: `--selftest` renders N frames, prints the path used and mean frame time, exits 0.

### Task 4: Windows shared texture
**Files:** `engine/src/share_win.rs`
- [ ] D3D shared NT handle plus fence; same `SharedFrame` shape.
- [ ] Check: CI builds on Windows. Graphics behaviour stays unverified until run on a Windows machine; the copied-frame path is the fallback.

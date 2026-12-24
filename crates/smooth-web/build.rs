//! Ensure `web/dist/` exists at compile time so `rust-embed` can
//! resolve its `#[folder = "web/dist/"]` annotation even on a fresh
//! worktree where the Vite build hasn't run yet. Without this, the
//! macro expansion fails (`get` not found on `WebAssets`) and the
//! whole workspace fails to build until the user runs
//! `pnpm build:web`.
//!
//! The placeholder gets overwritten on the first real `vite build`
//! and the directory is git-ignored at repo root.

use std::fs;
use std::path::PathBuf;

const PLACEHOLDER_FLOW: &[u8] = b"<!doctype html><head><meta charset=utf-8><title>SmoothFlow (placeholder)</title></head>\n<p>This is a build-time placeholder. Run <code>pnpm build:web</code> at the repo root, then rebuild <code>th</code>, to get SmoothFlow.</p>\n";
const PLACEHOLDER_QUEUE: &[u8] = b"<!doctype html><meta charset=utf-8><title>th ci-queue (placeholder)</title>\n<p>This is a build-time placeholder. Run <code>pnpm build:web</code> at the repo root, then rebuild <code>th</code>, to get the queue page.</p>\n";

fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR set by cargo");
    let dist = PathBuf::from(manifest_dir).join("web").join("dist");
    let index = dist.join("index.html");

    // `queue.html` is `th ci-queue web`'s page (SMOODEV-3371); a placeholder
    // keeps `smooth_web::queue::queue_router` serving something on a fresh
    // worktree too.
    let queue = dist.join("queue.html");
    // SmoothFlow, served by the daemon at `/flow`.
    let flow = dist.join("flow.html");
    if index.exists() {
        // Real build artifact present — nothing to do.
        println!("cargo:rerun-if-changed={}", index.display());
        if !queue.exists() {
            let _ = fs::write(&queue, PLACEHOLDER_QUEUE);
        }
        if !flow.exists() {
            let _ = fs::write(&flow, PLACEHOLDER_FLOW);
        }
        return;
    }

    if let Err(e) = fs::create_dir_all(&dist) {
        // Don't fail the build for a write hiccup; the macro will
        // produce a more useful error than this would.
        eprintln!("warning: smooth-web build.rs could not create {}: {e}", dist.display());
        return;
    }
    let placeholder = b"<!doctype html><meta charset=utf-8><title>smooth web (placeholder)</title>\n<p>This is a build-time placeholder. Run <code>pnpm build:web</code> at the repo root to populate the real SPA.</p>\n";
    if let Err(e) = fs::write(&index, placeholder) {
        eprintln!("warning: smooth-web build.rs could not write {}: {e}", index.display());
    }
    let _ = fs::write(&queue, PLACEHOLDER_QUEUE);
    let _ = fs::write(&flow, PLACEHOLDER_FLOW);
    // No `cargo:rerun-if-changed` for the placeholder — vite will
    // overwrite it, and we want subsequent builds to pick up the
    // real bundle without re-triggering this script.
}

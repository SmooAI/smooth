// Files from the phone (SMOODEV-4336), as crates/smooth-daemon/src/flow_files.rs takes them:
// in pieces, each at its place, and a path for the last one.
const parts = new Map();

/** What the pieces came to, by path: for the tests. */
export const kept = new Map();

export function takeFile({ id, name, at, data, done }) {
    if (!/^[A-Za-z0-9-]{8,64}$/.test(id ?? '')) return [400, { error: 'That file has no proper id.' }];
    const before = at === 0 ? Buffer.alloc(0) : parts.get(id);
    if (!before || before.length < at) return [400, { error: "Your Mac couldn't keep the file. Is its disk full?" }];
    const now = Buffer.concat([before.subarray(0, at), Buffer.from(data, 'base64')]);
    parts.set(id, now);
    if (!done) return [200, { at: now.length }];
    parts.delete(id);
    const path = `/Users/you/.smooth/phone-files/${id}/${name.replace(/[^\p{L}\p{N}._]+/gu, '-')}`;
    kept.set(path, now);
    return [200, { path }];
}

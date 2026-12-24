// Talks to the daemon's /api/board. It asks `th` only while the page is on show.

import { useCallback, useEffect, useRef, useState } from 'react';

import type { Teams } from './flow';
import { resolveTarget } from './operator';

export async function board<T>(path: string, body?: unknown): Promise<T> {
    const { http, token } = resolveTarget();
    const r = await fetch(`${http}/api/board${path}`, {
        method: body === undefined ? 'GET' : 'POST',
        headers: { 'content-type': 'application/json', ...(token ? { authorization: `Bearer ${token}` } : {}) },
        body: body === undefined ? undefined : JSON.stringify(body),
    });
    const said = await r.json().catch(() => null);
    if (r.status === 404 && said?.error === 'not_found') throw new Error('This Smooth is too old for SmoothFlow. Update th and restart Big Smooth.');
    if (!r.ok) throw new Error(said?.error ?? `The server answered ${r.status}`);
    return said as T;
}

export function terminalUrl(agent: string, cols: number, rows: number): string {
    const { http, token } = resolveTarget();
    const q = new URLSearchParams({ agent, cols: String(cols), rows: String(rows), ...(token ? { token } : {}) });
    return `${http.replace(/^http/, 'ws')}/api/board/terminal?${q}`;
}

/** Models and templates for one repo. They hardly change, so they are read once. */
/** Models and templates. `root` is '' while the board has no repo yet. */
export function useTeams(root: string | null) {
    const [teams, setTeams] = useState<Teams | null>(null);
    const [error, setError] = useState('');
    const reload = useCallback(async () => {
        if (root === null) return;
        try {
            setTeams(await board<Teams>(`/teams?${new URLSearchParams(root ? { root } : {})}`));
            setError('');
        } catch (e) {
            setError((e as Error).message);
        }
    }, [root]);
    useEffect(() => void reload(), [reload]);
    return { teams, error, reload };
}

const EVERY = 3000;

/** Keep reading `path` (null: nothing to read). The last answer stays while the next one fails. */
export function usePolled<T>(path: string | null) {
    const [got, setGot] = useState<{ path: string; data: T } | null>(null);
    const [error, setError] = useState('');
    const again = useRef(() => {});
    useEffect(() => {
        if (path === null) return;
        let timer: ReturnType<typeof setTimeout>;
        let turn = 0;
        const read = async () => {
            clearTimeout(timer);
            const mine = ++turn;
            try {
                const data = await board<T>(path);
                if (mine !== turn) return;
                setGot({ path, data });
                setError('');
            } catch (e) {
                if (mine !== turn) return;
                setError(e instanceof TypeError ? 'Smooth is not answering. Trying again.' : (e as Error).message);
            }
            if (!document.hidden) timer = setTimeout(read, EVERY);
        };
        const onShow = () => void (!document.hidden && read());
        again.current = () => void read();
        document.addEventListener('visibilitychange', onShow);
        void read();
        return () => {
            turn = -1;
            clearTimeout(timer);
            document.removeEventListener('visibilitychange', onShow);
        };
    }, [path]);
    const reload = useCallback(() => again.current(), []);
    // Never show one card's story under another's name.
    return { data: got && got.path === path ? got.data : null, error, reload };
}

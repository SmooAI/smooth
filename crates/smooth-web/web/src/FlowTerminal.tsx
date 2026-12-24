// One agent's real terminal. Closing it, or the page, leaves the agent running.

import { FitAddon } from '@xterm/addon-fit';
import { Terminal } from '@xterm/xterm';

import '@xterm/xterm/css/xterm.css';
import { useEffect, useRef, useState } from 'react';

import { terminalUrl } from './useBoard';

export default function FlowTerminal({ agent }: { agent: string }) {
    const box = useRef<HTMLDivElement>(null);
    const [isClosed, setClosed] = useState(false);
    const [turn, setTurn] = useState(0);

    useEffect(() => {
        const term = new Terminal({
            fontFamily: 'ui-monospace, "SF Mono", Menlo, monospace',
            fontSize: 13,
            cursorBlink: true,
            theme: { background: '#0d0a08', foreground: '#e4dad1', cursor: '#f58a6c', selectionBackground: '#4a3a30' },
        });
        const fit = new FitAddon();
        term.loadAddon(fit);
        term.open(box.current!);
        fit.fit();
        setClosed(false);
        const ws = new WebSocket(terminalUrl(agent, term.cols, term.rows));
        ws.binaryType = 'arraybuffer';
        const send = (data: string | Uint8Array<ArrayBuffer>) => ws.readyState === WebSocket.OPEN && ws.send(data);
        const text = new TextEncoder();
        ws.onmessage = (e) => term.write(new Uint8Array(e.data as ArrayBuffer));
        ws.onclose = () => setClosed(true);
        term.onData((d) => send(text.encode(d)));
        // Mouse reports in the old encoding are bytes, not text.
        term.onBinary((d) => send(Uint8Array.from(d, (c) => c.charCodeAt(0))));
        term.onResize((s) => send(JSON.stringify({ cols: s.cols, rows: s.rows })));
        const watch = new ResizeObserver(() => box.current?.clientWidth && fit.fit());
        watch.observe(box.current!);
        return () => {
            watch.disconnect();
            ws.onclose = null;
            ws.close();
            term.dispose();
        };
    }, [agent, turn]);

    return (
        <div className="term-body">
            <div className="term-screen" ref={box} />
            {isClosed && (
                <div className="term-over">
                    <span>This terminal is closed.</span>
                    <button className="alt" onClick={() => setTurn(turn + 1)}>
                        Open it again
                    </button>
                </div>
            )}
        </div>
    );
}

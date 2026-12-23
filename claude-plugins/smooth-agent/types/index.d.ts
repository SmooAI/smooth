/** One row of `th msg agents --json` (crates/smooth-cli/src/mail_roster.rs). */
export type Agent = {
    name: string;
    harness: string;
    title: string;
    summary: string;
    place: string;
    ago: string;
    is_working: boolean;
    is_quiet: boolean;
    needs_summary: boolean;
};
export type Message = { seq: number; id: string; peer: string; is_mine: boolean; body: string; at: string };

declare module 'claude-code' {
    interface PluginState {
        'smooth-agent': {
            agents: Shaped<Agent[]>;
            messages: Shaped<Message[]>;
            seen: number;
            mine: string[];
            picked: string;
            query: string;
            note: string;
            isOpen: boolean;
            isAll: boolean;
        };
    }
}

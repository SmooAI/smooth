// What was said with an agent, as `th board talk` gives it, and what the person does in it.
const LINE = 100;
const PERMISSION = {
    id: 'q-run',
    text: 'Bash command\n\nnpm test -- login\n\nDo you want to proceed?',
    options: ['Yes', "Yes, and don't ask again for npm test", 'No'],
    takes_words: false,
};
const OWN = {
    id: 'q-cache',
    text: 'Where should the keys be cached?',
    options: ['Redis\nShared by every server, one more thing to run', 'In memory\nNothing to run, gone after a restart', 'Type something'],
    takes_words: true,
};
const ELSEWHERE = { id: 'q-plan', text: 'Which of these should it change? Several can be ticked.', options: [], takes_words: false };

const ANSWER = `The login takes **1.9 s**, and two calls make up most of it:

| Call | Time | Can go |
|---|---|---|
| \`GET /session\` | 820 ms | yes, it is asked twice |
| \`GET /org\` | 640 ms | no, but it can wait |

What I would do:

1. Ask for the session once and keep it
2. Load the org after the first page is there
    - the menu shows a placeholder until then

\`\`\`ts
const session = await once('session', () => api.get('/session'));
\`\`\`

> Nothing else reads it before the first page.

Shall I go on?`;

const step = (title, more = {}) => ({ title, is_running: false, is_failed: false, asked: title, came_back: 'ok', ...more });
const work = (text, steps) => ({ by: 'work', text, steps });

const OPENING = {
    ada: [
        ...Array.from({ length: 12 }, (_, i) => [
            { by: 'you', text: `Earlier question ${i + 1}` },
            { by: 'agent', text: `Earlier answer ${i + 1}.` },
        ]).flat(),
        { by: 'you', text: 'Why is the login so slow?' },
        { by: 'agent', text: "I'll measure it first." },
        work('Read 2 files, ran a command', [
            step('Read src/login.ts', { came_back: 'export async function login() {\n    …\n}' }),
            step('Read src/session.ts'),
            step('npm run bench -- login', { asked: 'npm run bench -- login', came_back: 'login  1.9 s\n  GET /session  820 ms\n  GET /org      640 ms' }),
        ]),
        { by: 'agent', text: ANSWER },
        { by: 'you', text: 'Yes, and run the tests after' },
        work('Edited 2 files, a step failed', [
            step('Edit src/session.ts'),
            step('Edit src/login.ts', { is_failed: true, came_back: 'The file changed since it was read' }),
        ]),
    ],
    bob: [{ by: 'you', text: 'Cache the keys' }, work('Searched for "keys"', [step('Searched for "keys"')])],
    eve: [
        { by: 'you', text: 'Tidy the docs' },
        { by: 'note', text: 'Stopped' },
    ],
};

class Conversation {
    items = [];
    question = null;
    is_working = false;
    timers = [];

    constructor(name) {
        for (const item of OPENING[name] ?? []) this.add(item);
        if (name === 'ada') this.is_working = true;
        if (name === 'bob') this.question = OWN;
        if (name === 'eve') this.question = ELSEWHERE;
    }

    add({ steps = [], ...item }) {
        const id = String(this.items.length * LINE);
        this.items.push({ id, ...item, steps: steps.map((s, n) => ({ ...s, id: `${id}.${n}` })) });
        return this.items.at(-1);
    }

    later(ms, then) {
        this.timers.push(setTimeout(then, ms).unref());
    }

    answer(text) {
        this.is_working = true;
        this.later(900, () => {
            this.add({ by: 'agent', text });
            this.is_working = false;
        });
    }

    page({ before, after, step: wanted }) {
        if (wanted) {
            const s = this.items.flatMap((i) => i.steps).find((i) => i.id === wanted);
            return s ? [200, { title: s.title, asked: s.asked, came_back: s.came_back }] : [400, { error: 'no such step' }];
        }
        const end = this.items.length * LINE;
        let some = this.items.filter((i) => Number(i.id) < (before ?? end));
        // What isn't finished comes again.
        if (after !== undefined) some = this.items.filter((i) => Number(i.id) >= after || i.steps.some((s) => s.is_running));
        else some = some.slice(-10);
        const from = Number(some[0]?.id ?? 0);
        const items = some.map((i) => ({ ...i, steps: i.steps.map(({ asked: _, came_back: __, ...s }) => s) }));
        return [
            200,
            {
                items,
                from,
                to: end,
                is_start: after === undefined && from === 0,
                is_working: this.is_working,
                can_type: true,
                question: this.question ?? undefined,
            },
        ];
    }

    say(text) {
        if (this.question && !this.question.takes_words) return [400, { error: 'ada asks something first. Answer that, then write' }];
        if (this.question) {
            this.question = null;
            this.add({ by: 'note', text: `Answered: ${text}` });
            this.answer('I will do that.');
            return [200, { note: '' }];
        }
        // As long as it takes to read it.
        this.later(400, () => {
            this.add({ by: 'you', text });
            this.is_working = true;
            if (/\brun\b/i.test(text)) this.later(600, () => (this.question = PERMISSION));
            else if (/\blong\b/i.test(text)) this.add(work('Running npm test', [step('npm test', { is_running: true, came_back: '' })]));
            else this.answer(`You said: **${text.split('\n')[0]}**`);
        });
        return [200, { note: '' }];
    }

    stop() {
        this.timers.splice(0).forEach(clearTimeout);
        for (const s of this.items.flatMap((i) => i.steps)) s.is_running = false;
        if (this.is_working) this.add({ by: 'note', text: 'Stopped' });
        this.is_working = false;
        return [200, { note: '' }];
    }

    choose(id, n) {
        if (this.question?.id !== id) return [400, { error: "That question isn't there any more" }];
        const said = this.question.options[n].split('\n')[0];
        this.question = null;
        this.add(
            work(said === 'No' ? 'Was told no' : 'Ran npm test', [
                step('npm test -- login', { is_failed: said === 'No', came_back: said === 'No' ? 'The person said no' : '12 passed' }),
            ]),
        );
        this.answer(said === 'No' ? 'Then I leave it.' : `You chose **${said}**. Done.`);
        return [200, { note: '' }];
    }
}

/** Every agent's conversation on this Mac. */
export class Talks {
    #known = new Map();

    /** What to send back, or `null` when it isn't about a conversation. */
    answer(ask, w) {
        if (!['talk', 'say', 'stop', 'answer'].includes(ask)) return null;
        if (!this.#known.has(w.agent)) this.#known.set(w.agent, new Conversation(w.agent));
        const talk = this.#known.get(w.agent);
        if (ask === 'talk') return talk.page(w);
        if (ask === 'say') return talk.say(w.text);
        if (ask === 'stop') return talk.stop();
        return talk.choose(w.question, w.option);
    }
}

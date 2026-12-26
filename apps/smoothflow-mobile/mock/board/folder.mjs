// A folder's page and its files, as `th board folder` and `th board file` say them.

/** One page that says `text`, with the offsets a strict reader wants. */
function pdf(text) {
    const parts = [
        '<< /Type /Catalog /Pages 2 0 R >>',
        '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
        '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>',
        `<< /Length ${text.length + 33} >>\nstream\nBT /F 24 Tf 40 100 Td (${text}) Tj ET\nendstream`,
        '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    ];
    let out = '%PDF-1.4\n';
    const at = parts.map((p, i) => {
        const start = out.length;
        out += `${i + 1} 0 obj\n${p}\nendobj\n`;
        return start;
    });
    const xref = out.length;
    out += `xref\n0 6\n0000000000 65535 f \n${at.map((n) => `${String(n).padStart(10, '0')} 00000 n \n`).join('')}`;
    return `${out}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
}

const root = '/Users/you/dev/smooai/smooth';
const contents = {
    'docs/login-plan.md': '# Faster login\n\nTwo calls can go:\n\n1. The key is fetched **twice**.\n2. The profile can wait.\n',
    'login-audit.pdf': pdf('Login audit'),
};
const file = (name, by, ago) => ({ path: `${root}/${name}`, name, by, ago, size: contents[name]?.length ?? 18_400_000 });

export const folder = {
    about: 'Runs many coding agents on one machine without them tripping over each other.',
    branch: 'faster-login',
    changed: 3,
    link: 'https://github.com/SmooAI/smooth',
    pull: { number: 142, title: 'Faster login', url: 'https://github.com/SmooAI/smooth/pull/142', state: 'open' },
    stands: { text: 'The keys are cached. Logging in takes 0.8 s now.', next: 'Move the profile call to the background.', from: 'ada', ago: '12m' },
    commits: [
        { title: 'Cache the signing keys', by: 'Ada', ago: '12m' },
        { title: 'Measure the login', by: 'Ada', ago: '3h' },
    ],
    files: [file('docs/login-plan.md', 'ada', '12m'), file('login-audit.pdf', 'bob', '1h'), file('recordings/before.html', null, '1d')],
};

/** `[status, answer]` for one file. */
export function fileAnswer(path) {
    const known = folder.files.find((f) => f.path === path);
    if (!known) return [400, { error: 'that file is not here any more' }];
    const text = contents[known.name];
    if (text === undefined) return [400, { error: 'This file is 17 MB, too big to send to a phone. Open it on the Mac.' }];
    return [200, { path, data: Buffer.from(text).toString('base64') }];
}

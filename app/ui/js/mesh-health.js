/**
 * "Mesh" page, top part: network health seen from this PC (#237).
 * Figures come from `GET /v1/maillage/sante`: Veldra online, relays,
 * trusted sharers, listings with a source (per category), what arrived in
 * the last day, listings masked by vote, this PC's own part, and a 30-day
 * history kept on this PC. The animated map stays at the bottom of the page.
 */
import { api } from './api.js';
import { locale, t } from './i18n.js';
import { el, icon } from './ui.js';

const EVERY = 120_000;
const DAY = 86_400;

const nf = (n) => Number(n ?? 0).toLocaleString(locale());
const pct = (part, whole) => (whole ? Math.round((part / whole) * 100) : 0);

/** SVG path of `values` drawn in a `w` × `h` box. */
function path(values, w, h, min, max) {
    const span = max - min || 1;
    const step = values.length > 1 ? w / (values.length - 1) : 0;
    return values.map((v, i) => `${i ? 'L' : 'M'}${(i * step).toFixed(1)},${(h - ((v - min) / span) * h).toFixed(1)}`).join(' ');
}

function svg(viewBox, inner, cls) {
    const box = el('span', { class: cls });
    box.innerHTML = `<svg viewBox="${viewBox}" preserveAspectRatio="none" aria-hidden="true">${inner}</svg>`;
    return box;
}

function spark(values, tone) {
    if (values.length < 2) return null;
    const min = Math.min(...values);
    const max = Math.max(...values);
    return svg('0 0 200 34', `<path d="${path(values, 200, 30, min, max === min ? min + 1 : max)}" transform="translate(0 2)"/>`, `mh-spark mh-spark--${tone}`);
}

/** Change against about a week ago, for the "trend" line of a tile. */
function trend(history, pick) {
    if (history.length < 2) return null;
    const last = pick(history.at(-1));
    const past = pick(history[Math.max(0, history.length - 8)]);
    if (!past) return null;
    return Math.round(((last - past) / past) * 100);
}

function tile(iconName, label, number, unit, line, tone, sparkValues, sparkTone) {
    return el('div', { class: 'card mh-tile' },
        el('span', { class: 'mh-tile__label' }, icon(iconName, 'icon--sm'), el('span', { text: label })),
        el('span', { class: 'mh-tile__num' }, el('span', { text: number }), unit && el('small', { text: unit })),
        line && el('span', { class: `mh-tile__trend mh-tile__trend--${tone}` }, line),
        sparkValues && spark(sparkValues, sparkTone));
}

function trendText(change) {
    if (change === null) return [t('health.trendNew'), 'flat'];
    if (Math.abs(change) < 2) return [t('health.trendStable'), 'flat'];
    return [t(change > 0 ? 'health.trendUp' : 'health.trendDown', { n: Math.abs(change) }), change > 0 ? 'up' : 'down'];
}

function verdict(now, history) {
    const alive = pct(now.alive, now.listings);
    const change = trend(history, (d) => d.online);
    if (now.online <= 1 && now.relays === 0) return ['bad', t('health.alone'), t('health.aloneText')];
    if (alive < 40 || (change !== null && change <= -25)) {
        return ['warn', t('health.fragile'), t('health.fragileText', { alive })];
    }
    return ['ok', t('health.good'), t(change !== null && change > 0 ? 'health.goodMore' : 'health.goodText', { alive })];
}

function chart(history) {
    const W = 640;
    const H = 170;
    const values = history.map((d) => d.online);
    // Round grid lines: a step of 1, 2 or 5 × 10^k, about four of them.
    const low = Math.min(...values);
    const high = Math.max(...values);
    const raw = Math.max(1, (high - low) / 4);
    const unit = 10 ** Math.floor(Math.log10(raw));
    const step = [1, 2, 5, 10].map((m) => m * unit).find((v) => v >= raw);
    const min = Math.max(0, Math.floor(low / step) * step);
    const max = Math.max(min + step, Math.ceil(high / step) * step);
    const line = path(values, W - 40, H, min, max).replace(/([ML])([\d.]+)/g, (_, c, x) => c + (Number(x) + 40).toFixed(1));
    const ticks = [];
    for (let v = min; v <= max; v += step) ticks.push(v);
    const grid = ticks.map((v) => {
        const y = (H - ((v - min) / (max - min || 1)) * H).toFixed(1);
        return `<line class="mh-grid" x1="40" x2="${W}" y1="${y}" y2="${y}"/><text x="0" y="${Number(y) + 4}">${nf(v)}</text>`;
    }).join('');
    const day = (d) => new Date(d.day * DAY * 1000).toLocaleDateString(locale(), { day: 'numeric', month: 'numeric' });
    const mid = history[Math.floor(history.length / 2)];
    const labels = `<text x="40" y="${H + 16}">${day(history[0])}</text>`
        + `<text x="${(W + 40) / 2}" y="${H + 16}" text-anchor="middle">${day(mid)}</text>`
        + `<text x="${W}" y="${H + 16}" text-anchor="end">${day(history.at(-1))}</text>`;
    return svg(`0 0 ${W} ${H + 20}`, `${grid}<path class="mh-area" d="${line} L${W},${H} L40,${H} Z"/><path class="mh-line" d="${line}"/>${labels}`, 'mh-chart');
}

function bars(categories) {
    return el('div', { class: 'mh-bars' }, categories.filter((c) => c.total > 0).slice(0, 7).map((c) => {
        const p = pct(c.alive, c.total);
        const tone = p >= 70 ? 'ok' : p >= 50 ? 'warn' : 'bad';
        return el('div', { class: 'mh-bar' },
            el('span', { text: t(`category.${c.category}`) }),
            el('i', {}, el('b', { class: `mh-bar__fill mh-bar__fill--${tone}`, style: `width:${p}%` })),
            el('span', {}, el('strong', { text: `${p} %` }), ` · ${nf(c.total)}`));
    }));
}

function render(root, data) {
    const now = data.now;
    const history = data.history ?? [];
    const [tone, title, text] = verdict(now, history);
    const online = history.map((d) => d.online);
    const [onlineLine, onlineTone] = trendText(trend(history, (d) => d.online));
    const [trustLine, trustTone] = trendText(trend(history, (d) => d.trusted));
    const alivePct = pct(now.alive, now.listings);
    const card = (iconName, heading, aside, ...body) => el('div', { class: 'card mh-card' },
        el('h2', {}, icon(iconName, 'icon--sm'), el('span', { text: heading }), aside && el('small', { text: aside })), ...body);

    root.replaceChildren(
        el('div', { class: 'mh-head' },
            el('h2', {}, icon('gauge', 'icon--sm'), el('span', { text: t('health.title') })),
            el('span', { text: t('health.sub') })),
        el('div', { class: `mh-status mh-status--${tone}` },
            el('span', { class: 'mh-status__dot' }),
            el('div', {}, el('strong', { text: title }), el('span', { text })),
            el('small', { text: t('health.updated', { time: new Date(now.at * 1000).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' }) }) })),
        el('div', { class: 'mh-tiles' },
            tile('users', t('health.online'), nf(now.online), t('health.onlineUnit'), onlineLine, onlineTone, online, 'primary'),
            tile('shield', t('health.trusted'), nf(now.trusted_sharers), t('health.trustedUnit'), trustLine, trustTone, history.map((d) => d.trusted), 'ok'),
            tile('layers', t('health.alive'), nf(now.alive), t('health.aliveUnit', { n: nf(now.listings) }),
                t('health.alivePct', { n: alivePct }), alivePct >= 60 ? 'up' : 'down', history.map((d) => pct(d.alive, d.listings)), 'ok'),
            tile('server', t('health.relays'), nf(now.relays), null, ...trendText(trend(history, (d) => d.relays)), history.map((d) => d.relays), 'muted'),
            tile('plus', t('health.new'), nf(now.new_day), t('health.newUnit'),
                now.new_day ? t('health.newArchive', { n: pct(now.new_day_archive, now.new_day) }) : null, 'flat', null),
            tile('alert', t('health.masked'), nf(now.masked_by_vote), t('health.maskedUnit'),
                el('a', { href: '#journal', text: t('health.journal') }), 'link', null)),
        el('div', { class: 'mh-row' },
            card('users', t('health.chartTitle'), t('health.chartAside'),
                history.length >= 2 ? chart(history) : el('p', { class: 'mh-empty', text: t('health.chartEmpty') }),
                el('p', { class: 'mh-legend' }, el('i'), el('span', { text: t('health.chartLegend') }))),
            card('layers', t('health.barsTitle'), null,
                bars(now.categories ?? []),
                el('h2', {}, icon('heart', 'icon--sm'), el('span', { text: t('health.mine') })),
                el('div', { class: 'mh-mine' },
                    el('div', {}, icon('check-circle', 'icon--sm'), el('span', { text: now.mine ? t('health.mineCount', { n: nf(now.mine) }) : t('health.mineNone') })),
                    now.mine_alone > 0 && el('div', { class: 'mh-mine__warn' }, icon('alert', 'icon--sm'),
                        el('span', {}, t('health.mineAlone', { n: nf(now.mine_alone) }), ' ', el('a', { href: '#partages', text: t('health.mineSee') })))))),
        el('p', { class: 'mh-note' }, icon('info', 'icon--sm'), el('span', { text: t('health.note') })));
    root.hidden = false;
}

export function initMeshHealth() {
    const root = document.querySelector('[data-mesh-health]');
    if (!root) return;
    let timer = null;
    const refresh = async () => {
        try {
            render(root, await api.meshHealth());
        } catch {
            /* older service without the route, or unavailable: map only */
        }
    };
    document.addEventListener('view:show', (event) => {
        clearInterval(timer);
        if (event.detail !== 'maillage') return;
        refresh();
        timer = setInterval(refresh, EVERY);
    });
}

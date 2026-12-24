// Interface stage of the test chain (tools/chain/ui.sh): the real interface,
// served by a veldrad on its web page, in a real browser.
//
// 1. Visual test (required before any merge and any release, docs/HOW-WE-WORK.md):
//    every main page and every settings section, in dark and light, wide and
//    narrow window, compared with the reviewed reference screenshots of
//    baselines/. Layout checks catch what a screenshot alone could hide:
//    right panel shown on a wide window, no page wider than the window, no
//    stylesheet block lost (issue #203).
// 2. Journey: a user signs in, searches, opens a listing, then switches the
//    interface to English.
// No script error may appear in the console.
const path = require('path');
const { test, expect } = require('@playwright/test');

const PASSWORD = process.env.UI_PASSWORD;
// What changes on every run (clock, dates, the moving mesh, build date and
// commit, the test account's public key): hidden in the screenshots.
const moving = (page) => [page.locator('[data-clock], .os-clock, time, [data-mesh-canvas], [data-moving], [data-public-key]')];

// Main pages, in menu order. "en-ligne" (people online) has no menu entry: reached by its address.
const VIEWS = ['accueil', 'catalogue', 'demandes', 'chaines', 'telechargements', 'partages',
    'chat', 'messages', 'maillage', 'wiki', 'forum', 'journal', 'reglages'];

function watchErrors(page) {
    const errors = [];
    page.on('pageerror', (e) => errors.push(e.message));
    page.on('console', (m) => {
        // 401 before signing in: expected (the page asks whether a session exists).
        if (m.type() === 'error' && !m.text().includes('401')) errors.push(m.text());
    });
    // The console line of a failed request has no address: name it here.
    page.on('response', (r) => {
        if (r.status() >= 400 && r.status() !== 401) errors.push(`${r.status()} ${r.url()}`);
    });
    return errors;
}

// Not "load": a picture from outside (the network is cut) can hold it. On
// the test machine the first load sometimes never ended (#204): it is tried
// again, and the requests still waiting are written to the log.
async function openPage(page, url = '/') {
    const pending = new Map();
    const track = (r) => pending.set(r, Date.now());
    const done = (r) => pending.delete(r);
    page.on('request', track);
    page.on('requestfinished', done);
    page.on('requestfailed', done);
    try {
        for (let attempt = 1; ; attempt++) {
            try {
                await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 60_000 });
                // A stylesheet that never comes blocks the drawing (and every
                // screenshot) even once the document is read: tried again too.
                const end = Date.now() + 15_000;
                while ([...pending.keys()].some((r) => r.resourceType() === 'stylesheet') && Date.now() < end) {
                    await page.waitForTimeout(250);
                }
                if ([...pending.keys()].some((r) => r.resourceType() === 'stylesheet')) {
                    throw new Error('a stylesheet never came');
                }
                return;
            } catch (err) {
                const waiting = [...pending].map(([r, t]) => `${new URL(r.url()).pathname} (${Math.round((Date.now() - t) / 1000)} s)`);
                console.log(`page load ${attempt} did not end; waiting: ${waiting.join(', ') || 'nothing'}`);
                if (attempt >= 3) throw err;
                pending.clear();
            }
        }
    } finally {
        page.off('request', track);
        page.off('requestfinished', done);
        page.off('requestfailed', done);
    }
}

async function signIn(page) {
    await openPage(page);
    await expect(page.locator('input[name=pseudo]:visible')).toHaveValue('testeur');
    await page.fill('input[name=password]:visible', PASSWORD);
    await page.click('button[type=submit]:visible');
    await expect(page.locator('[data-view="accueil"]')).toBeVisible({ timeout: 30_000 });
}

// Stylesheet blocks: a lost brace turns "@media (…) {" into a media rule that
// matches nothing ("not all") and lets its inner rules apply everywhere.
async function brokenStylesheets(page) {
    return page.evaluate(() => {
        const bad = [];
        const walk = (rules, href) => {
            for (const r of rules) {
                if (r instanceof CSSMediaRule && r.media.mediaText === 'not all') {
                    bad.push(`${href}: @media matching nothing (${r.cssText.slice(0, 80)})`);
                }
                if (r.cssRules) walk(r.cssRules, href);
            }
        };
        for (const sheet of document.styleSheets) {
            try { walk(sheet.cssRules, sheet.href || 'inline'); } catch { /* other origin */ }
        }
        return bad;
    });
}

// Through the menu; a page whose entry is hidden here (chat and messages
// when the chat is off) is opened by its address. Returns false when the page
// cannot be shown at all on this server.
async function openView(page, view) {
    const link = page.locator(`a[data-view-link="${view}"]`);
    if (await link.isVisible()) await link.click();
    else await page.evaluate((v) => { location.hash = v; }, view);
    const shown = page.locator(`[data-view="${view}"]`);
    try {
        await expect(shown).toBeVisible({ timeout: 10_000 });
    } catch {
        test.info().annotations.push({ type: 'skipped page', description: view });
        return false;
    }
    await page.waitForTimeout(800);
    return true;
}

// The page itself never scrolls, only #content does: the top bar stays in
// place and the catalogue header is in view (#242).
async function expectLayoutInPlace(page, what, { header = true } = {}) {
    const at = await page.evaluate(() => {
        const content = document.getElementById('content').getBoundingClientRect();
        const title = document.querySelector('[data-view="catalogue"] .view-head__title')?.getBoundingClientRect();
        return {
            // Right under the server banner on the web page, at the very top in the app.
            bar: Math.round(document.querySelector('.topbar').getBoundingClientRect().top
                - (document.querySelector('.web-banner')?.getBoundingClientRect().bottom ?? 0)),
            page: document.scrollingElement.scrollTop + document.body.scrollTop,
            title: title ? Math.round(title.top - content.top) : null,
        };
    });
    expect(at.bar, `${what}: top bar moved`).toBe(0);
    expect(at.page, `${what}: the page itself scrolled`).toBe(0);
    if (header && at.title !== null) expect(at.title, `${what}: catalogue header hidden`).toBeGreaterThanOrEqual(0);
}

// The pointer is parked in a corner (no hover effect left on a menu entry)
// and what changes with time is hidden (screenshot.css).
async function shot(page, name) {
    const { width, height } = page.viewportSize();
    await page.mouse.move(width - 4, height - 4);
    await page.waitForTimeout(200);
    await expect(page).toHaveScreenshot(`${name}.png`, {
        mask: moving(page),
        stylePath: path.join(__dirname, 'screenshot.css'),
    });
}

test('visual: every main page, light and dark, wide and narrow', async ({ page }) => {
    test.setTimeout(600_000);
    const errors = watchErrors(page);
    await signIn(page);
    await page.waitForTimeout(1500);

    await test.step('layout on a wide window', async () => {
        // Soft checks: the run goes on and takes every screenshot, then fails.
        expect.soft(await brokenStylesheets(page), 'stylesheet blocks lost').toEqual([]);
        await expect(page.locator('.sidebar')).toBeVisible();
        const panel = page.locator('.shell .activity');
        await expect.soft(panel, 'right panel (network, online contacts) on a wide window').toBeVisible();
        const box = await panel.boundingBox();
        if (box) {
            expect.soft(box.width, 'right panel width').toBeGreaterThan(200);
            expect.soft(Math.round(box.x + box.width), 'right panel against the window edge')
                .toBeGreaterThanOrEqual(page.viewportSize().width - 2);
        }
    });

    await test.step('main pages, dark', async () => {
        for (const view of VIEWS) {
            if (!(await openView(page, view))) continue;
            const width = await page.evaluate(() => document.documentElement.scrollWidth);
            expect.soft(width, `page "${view}" wider than the window`).toBeLessThanOrEqual(page.viewportSize().width);
            await shot(page, `v-${view}`);
        }
        if (await openView(page, 'en-ligne')) await shot(page, 'v-en-ligne');
    });

    await test.step('Home: dashboard, then the desktop and back', async () => {
        expect(await openView(page, 'accueil')).toBe(true);
        await expect(page.locator('[data-dash]')).toBeVisible();
        await page.click('.dash-card__desk');
        await expect(page.locator('[data-os]')).toBeVisible();
        await expect(page.locator('[data-dash]')).toBeHidden();
        await page.waitForTimeout(800);
        await shot(page, 'v-bureau');
        await page.click('[data-os-back]');
        await expect(page.locator('[data-dash]')).toBeVisible();
    });

    await test.step('settings sections', async () => {
        expect(await openView(page, 'reglages')).toBe(true);
        // Sections hidden on this server (account, for example) are left out.
        const targets = await page.locator('a.settings-nav__link[data-target]:visible')
            .evaluateAll((links) => links.map((a) => a.dataset.target));
        expect(targets.length).toBeGreaterThan(10);
        for (const target of targets) {
            await page.click(`a.settings-nav__link[data-target="${target}"]`);
            await expect(page.locator(`#${target}`)).toBeVisible();
            await page.waitForTimeout(500);
            await shot(page, `r-${target}`);
        }
    });

    await test.step('Settings › This server, tab by tab', async () => {
        await page.click('a.settings-nav__link[data-target="s-ce-serveur"]');
        const tabs = page.locator('#s-ce-serveur .srv-tab');
        await expect(tabs.first()).toBeVisible();
        for (const tab of await tabs.evaluateAll((list) => list.map((b) => b.dataset.tab))) {
            await page.click(`#s-ce-serveur .srv-tab[data-tab="${tab}"]`);
            await page.waitForTimeout(700);
            await shot(page, `ce-serveur-${tab}`);
        }
        await page.click('#s-ce-serveur .srv-tab[data-tab="vue"]');
    });

    await test.step('light theme', async () => {
        await page.evaluate(() => { document.documentElement.dataset.theme = 'light'; });
        for (const view of ['accueil', 'catalogue', 'reglages']) {
            if (await openView(page, view)) await shot(page, `clair-${view}`);
        }
        await page.evaluate(() => { document.documentElement.dataset.theme = 'dark'; });
    });

    await test.step('narrow window', async () => {
        await page.setViewportSize({ width: 1000, height: 800 });
        expect(await openView(page, 'accueil')).toBe(true);
        await expect.soft(page.locator('.shell .activity'), 'right panel folded on a narrow window').toBeHidden();
        await expect.soft(page.locator('.activity-open'), 'button to open the right panel').toBeVisible();
        await shot(page, 'etroit-accueil');
        if (await openView(page, 'catalogue')) await shot(page, 'etroit-catalogue');
    });

    expect(errors, 'script errors in the console').toEqual([]);
});

test('sign in, search, listing, language', async ({ page }) => {
    const errors = watchErrors(page);

    await test.step('sign in', async () => {
        await signIn(page);
        await expect(page.locator('a[data-view-link="catalogue"]')).toContainText('Catalogue');
        await page.waitForTimeout(1500);
        await shot(page, '1-accueil');
    });

    await test.step('search', async () => {
        await page.fill('[data-search]', 'lumière');
        await page.press('[data-search]', 'Enter');
        const cards = page.locator('[data-view="catalogue"] .poster-card');
        await expect(cards.first()).toBeVisible({ timeout: 30_000 });
        expect(await cards.count()).toBeGreaterThan(5);
        await expect(cards.first().locator('.poster-card__title')).toContainText('lumière');
        await page.waitForTimeout(1000);
        await shot(page, '2-recherche');
    });

    await test.step('open a listing', async () => {
        const first = page.locator('[data-view="catalogue"] .poster-card').first();
        const title = (await first.locator('.poster-card__title').innerText()).trim();
        await first.click();
        const dialog = page.locator('#listing-dialog');
        await expect(dialog).toBeVisible({ timeout: 30_000 });
        await expect(dialog.locator('[data-listing-body]')).toContainText(title);
        await page.waitForTimeout(1000);
        await shot(page, '3-fiche');
        await dialog.locator('[data-close]').first().click();
        await expect(dialog).toBeHidden();
    });

    await test.step('catalogue: "see all of this film" from a scrolled list (#242)', async () => {
        const cards = page.locator('[data-view="catalogue"] .poster-card');
        const dialog = page.locator('#listing-dialog');
        // A film or a series further down the list: the catalogue is scrolled.
        let found = false;
        for (let i = Math.min(await cards.count(), 12) - 1; i >= 0 && !found; i--) {
            await cards.nth(i).scrollIntoViewIfNeeded();
            await cards.nth(i).click();
            await expect(dialog).toBeVisible({ timeout: 30_000 });
            found = await dialog.locator('.listing__work').isVisible();
            if (!found) {
                await dialog.locator('[data-close]').first().click();
                await expect(dialog).toBeHidden();
            }
        }
        if (!found) {
            test.info().annotations.push({ type: 'skipped step', description: 'no film or series among the first listings' });
            return;
        }
        // The list was scrolled down to this card on purpose: only the bar and the page.
        await expectLayoutInPlace(page, 'open listing', { header: false });
        await dialog.locator('.listing__work').click();
        await expect(dialog).toBeHidden();
        await page.waitForTimeout(1500);
        await expectLayoutInPlace(page, 'see all of this film');
        expect(await page.evaluate(() => document.getElementById('content').scrollTop), 'catalogue back at its top').toBe(0);
        // The listing itself is among the results.
        await expect(page.locator('[data-view="catalogue"] .poster-card').first()).toBeVisible({ timeout: 15_000 });
        await shot(page, 'catalogue-oeuvre');
        // Back to the whole catalogue.
        await page.fill('[data-search]', 'lumière');
        await page.press('[data-search]', 'Enter');
        await page.waitForTimeout(1500);
        await expectLayoutInPlace(page, 'new search');
    });

    await test.step('catalogue: every origin ticked (#227), no Archive.org (#256)', async () => {
        const view = page.locator('[data-view="catalogue"]');
        await expect(view.locator('[data-cat-welcome]')).toHaveCount(0);
        await view.locator('[data-filter-toggle]').click();
        const panel = view.locator('[data-cat-filters]');
        await expect(panel).toBeVisible();
        await expect(panel.locator('input[name=origins]:checked')).toHaveCount(2);
        // Inside the page column, not cut on its left (#242).
        const sides = await page.evaluate(() => {
            const p = document.querySelector('[data-cat-filters]').getBoundingClientRect();
            const c = document.getElementById('content').getBoundingClientRect();
            return { left: p.left - c.left, right: c.right - p.right };
        });
        expect(sides.left, 'filter panel cut on its left').toBeGreaterThanOrEqual(0);
        expect(sides.right, 'filter panel cut on its right').toBeGreaterThanOrEqual(0);
        await expectLayoutInPlace(page, 'filter panel');
        // A missing translation shows its key ("flt.origins.pair", #191).
        expect(await panel.innerText()).not.toMatch(/\bflt\.[\w.]+/);
        await page.keyboard.press('Escape');
        await expect(panel).toBeHidden();
    });

    await test.step('Settings › Blocked and muted on the web page: mute, then lift', async () => {
        await page.click('a[href="#reglages"]');
        await page.click('a.settings-nav__link[data-target="s-bloques"]');
        const section = page.locator('#s-bloques');
        await expect(section).toBeVisible();
        const rows = section.locator('.section__group').first().locator('.fo-row');
        await expect(rows).toHaveCount(0);
        // Someone typed as a full fingerprint (no need to be known here).
        await section.locator('.fo-add input').fill('ab'.repeat(32));
        await section.locator('.fo-add button').first().click();
        const dialog = page.locator('dialog.fo-dialog');
        await expect(dialog).toBeVisible();
        await dialog.locator('.fo-modal__foot .btn--primary').click();
        await expect(dialog).toBeHidden();
        await expect(rows).toHaveCount(1, { timeout: 15_000 });
        await rows.first().locator('button').last().click();
        await expect(rows).toHaveCount(0, { timeout: 15_000 });
    });

    await test.step('forum on the web page: a new topic, then a reply (#247)', async () => {
        await page.click('a[data-view-link="forum"]');
        const view = page.locator('[data-view="forum"]');
        await view.locator('[data-forum-new]').click();
        const dialog = page.locator('dialog.fo-dialog[open]');
        await expect(dialog).toBeVisible();
        const subject = `Web page topic ${Date.now()}`;
        await dialog.locator('input[name=title]').fill(subject);
        await dialog.locator('textarea[name=text]').fill('Written from the server web page.');
        await dialog.locator('.btn--primary').click();
        // Signed by the server with the account, then the proof of work.
        await expect(dialog).toBeHidden({ timeout: 60_000 });
        await expect(view).toContainText(subject, { timeout: 30_000 });
        await expect(view).toContainText('Written from the server web page.');
    });

    await test.step('switch the interface to English', async () => {
        await page.click('a[href="#reglages"]');
        await page.click('a[data-target="s-langue"]');
        const form = page.locator('form[data-form="language"]');
        await form.locator('select[name=continent]').selectOption('europe');
        await form.locator('select[name=locale]').selectOption('en-GB');
        await Promise.all([
            page.waitForEvent('load'),
            form.locator('button[type=submit]').click(),
        ]);
        await expect(page.locator('a[data-view-link="accueil"]')).toContainText('Home', { timeout: 30_000 });
        await expect(page.locator('a[data-view-link="partages"]')).toContainText('My shares');
        await page.waitForTimeout(1500);
        await shot(page, '4-anglais');
    });

    expect(errors, 'script errors in the console').toEqual([]);
});

// "Others" while the service is busy left "My listings" on screen, with an
// error to dismiss (#257): the page empties the grid, waits and asks again.
test('busy service: the filter never keeps the previous listings', async ({ page }) => {
    let refusals = 0;
    const answers = [];
    await page.route('**/v1/catalogue/search', async (route) => {
        const asked = route.request().postDataJSON();
        if (asked.owner === 'autres' && asked.limit > 1 && refusals < 2) {
            refusals += 1;
            // What the service answers when it cuts a read (see web_page.rs).
            await route.fulfill({ status: 503, json: { error: 'Le catalogue est très occupé…' } });
            return;
        }
        const response = await route.fetch();
        if (asked.owner === 'autres' && asked.limit > 1) answers.push(await response.json());
        await route.fulfill({ response });
    });
    await signIn(page);
    await page.goto('/#catalogue');
    const cards = page.locator('[data-view="catalogue"] .poster-card');
    await expect(cards.first()).toBeVisible({ timeout: 30_000 });
    await page.evaluate(() => {
        const input = document.querySelector('input[name="owner"][value="autres"]');
        input.checked = true;
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await expect.poll(() => refusals, { timeout: 10_000 }).toBeGreaterThan(0);
    await expect(cards).toHaveCount(0);
    await expect(page.locator('.cat-busy')).toBeVisible();
    await expect(cards.first()).toBeVisible({ timeout: 20_000 });
    expect(refusals).toBe(2);
    const titles = answers[0].items.map((i) => i.title);
    expect(titles).toContain((await cards.first().locator('.poster-card__title').innerText()).trim());
});

// A server without an account: its page opens on the first-start wizard
// (nothing is created: the account step is only looked at).
test('first start on the web page', async ({ page }) => {
    test.skip(!process.env.UI_SETUP_URL, 'no second server');
    const errors = watchErrors(page);
    await openPage(page, process.env.UI_SETUP_URL);
    const wizard = page.locator('.web-setup');
    await expect(wizard).toBeVisible({ timeout: 30_000 });
    await page.waitForTimeout(1000);
    for (const way of ['create', 'restore', 'link']) {
        await wizard.locator(`input[name="web-setup-way"][value="${way}"]`).check({ force: true });
        await page.waitForTimeout(300);
        await shot(page, `premier-demarrage-${way}`);
    }
    expect(errors, 'script errors in the console').toEqual([]);
});

// Проверка мобильной версии: открывает страницу как телефон (Android Chrome и iPhone Safari),
// вставляет ссылку, ждёт треки и звук, листает экраны, меняет тему и снимает скриншоты.
// Локально с MOCK=1 вместо SoundCloud подставляется заглушка, в CI всё идёт по-настоящему.
import { chromium, webkit, devices } from 'playwright';
import fs from 'node:fs';

const BASE = process.env.BASE || 'http://localhost:8080/';
const LINK = process.env.LINK || 'https://soundcloud.com/forss/sets/soulhack';
const LONG = 'https://soundcloud.com/forss/sets/soulhack';
const OUT = process.env.OUT || 'shots';
const MOCK = process.env.MOCK === '1';
fs.mkdirSync(OUT, { recursive: true });

const sleep = ms => new Promise(r => setTimeout(r, ms));
const stamp = () => new Date().toISOString().slice(11, 19);
const log = (...a) => console.log(stamp(), ...a);

const MOCK_API = `
window.SC = { Widget: (function () {
  const E = { READY: 'ready', PLAY: 'play', PAUSE: 'pause', FINISH: 'finish', PLAY_PROGRESS: 'playProgress', ERROR: 'error' };
  function W() {
    const h = {}; let idx = 0, playing = false, pos = 0, timer = 0;
    const sounds = Array.from({ length: 60 }, (_, i) => i < 40
      ? { id: 1000 + i, title: 'Трек номер ' + (i + 1) + ' с довольно длинным названием для проверки обрезки', duration: 180000 + i * 1000, user: { username: 'Исполнитель ' + (i % 5) }, artwork_url: 'https://i1.sndcdn.com/artworks-mock' + i + '-large.jpg', permalink_url: 'https://soundcloud.com/a/t' + i }
      : { id: 1000 + i });
    const emit = (e, d) => (h[e] || []).forEach(f => f(d));
    let unlocked = false;
    window.addEventListener('message', e => { if (e.data === 'unlock') { unlocked = true; api.play(); } });
    const api = {
      bind(e, f) { (h[e] = h[e] || []).push(f); },
      play() { if (window.__BLOCK && !unlocked) { emit('play'); setTimeout(() => emit('pause'), 80); return; } if (playing) return; playing = true; emit('play'); clearInterval(timer); timer = setInterval(() => { pos += 250; emit('playProgress', { currentPosition: pos, relativePosition: pos / 180000 }); }, 250); },
      pause() { playing = false; clearInterval(timer); emit('pause'); },
      toggle() { playing ? api.pause() : api.play(); },
      skip(i) { idx = i; pos = 0; if (playing) setTimeout(() => emit('play'), 50); },
      seekTo(ms) { pos = ms; },
      getSounds(cb) { cb(sounds); },
      getCurrentSound(cb) { cb(sounds[idx]); },
      getCurrentSoundIndex(cb) { cb(idx); },
      getDuration(cb) { cb(sounds[idx].duration || 180000); },
      load(u, o) { setTimeout(() => o && o.callback && o.callback(), 50); }
    };
    setTimeout(() => emit('ready'), 300);
    return api;
  }
  W.Events = E; return W;
})() };`;

async function installMock(ctx) {
  await ctx.route('https://w.soundcloud.com/player/**', r => r.fulfill({ contentType: 'text/html', body: '<body style="margin:0;background:#1d1d1d;color:#bbb;font:14px sans-serif;padding:14px">Заглушка плеера SoundCloud<br><button class="playButton" title="Play" onclick="parent.postMessage(\'unlock\',\'*\')">play</button></body>' }));
  await ctx.route('https://i1.sndcdn.com/**', r => r.fulfill({ contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="500" height="500"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#ff7a59"/><stop offset="1" stop-color="#3a2bd6"/></linearGradient></defs><rect width="500" height="500" fill="url(#g)"/><circle cx="250" cy="250" r="120" fill="#fff" fill-opacity=".35"/></svg>' }));
  await ctx.route('https://w.soundcloud.com/player/api.js', r => r.fulfill({ contentType: 'text/javascript', body: MOCK_API }));
  await ctx.route('https://soundcloud.com/oembed**', r => {
    const u = decodeURIComponent(new URL(r.request().url()).searchParams.get('url') || '');
    const tr = /tracks\/(\d+)/.exec(u);
    const body = tr
      ? { title: 'Название ' + tr[1] + ' by Mocker', author_name: 'Mocker', thumbnail_url: null }
      : { title: 'Тестовый плейлист by Mocker', author_name: 'Mocker', thumbnail_url: null, html: '<iframe src="https://w.soundcloud.com/player/?visual=true&amp;url=https%3A%2F%2Fapi.soundcloud.com%2Fplaylists%2F123&amp;show_artwork=true"></iframe>' };
    return r.fulfill({ contentType: 'application/json', headers: { 'access-control-allow-origin': '*' }, body: JSON.stringify(body) });
  });
}

const summary = [];

async function run(name, launcher, deviceName, link, o = {}) {
  const res = { name, device: deviceName, link: link.replace(/^(https:\/\/[^/]+\/[^/]+).*/, '$1/…'), checks: [], notes: [], errors: [], failed: [], http: [], critical: !!o.critical };
  const check = (what, ok, detail = '') => { res.checks.push({ what, ok: !!ok, detail: String(detail) }); log(ok ? 'ok  ' : 'FAIL', name, '-', what, detail); return ok; };
  const note = t => { res.notes.push(t); log('note', name, '-', t); };
  summary.push(res);

  let browser;
  try {
    const launchOpts = { ...(o.launch || {}) };
    try {
      browser = await launcher.launch(launchOpts);
    } catch (e) {
      if (!launchOpts.channel) throw e;
      note('канал ' + launchOpts.channel + ' недоступен, взят встроенный Chromium: ' + String(e).split('\n')[0]);
      delete launchOpts.channel;
      browser = await launcher.launch(launchOpts);
    }
    res.browser = browser.version();
    const ctx = await browser.newContext({ ...devices[deviceName], locale: 'ru-RU', timezoneId: 'Europe/Moscow' });
    if (MOCK) { await installMock(ctx); if (process.env.BLOCK === '1') await ctx.addInitScript(() => { window.__BLOCK = true; }); }
    const page = await ctx.newPage();
    page.on('console', m => { if (m.type() === 'error') res.errors.push('console: ' + m.text().slice(0, 220)); });
    page.on('pageerror', e => res.errors.push('pageerror: ' + String(e).slice(0, 220)));
    page.on('response', r => { if (r.status() >= 400) res.http.push(r.status() + ' ' + r.url().slice(0, 110)); });
    page.on('requestfailed', r => { const u = r.url(); if (/soundcloud|sndcdn/.test(u)) res.failed.push(u.slice(0, 110) + ' ' + ((r.failure() || {}).errorText || '')); });
    const shot = async tag => { try { await page.screenshot({ path: `${OUT}/${name}-${tag}.png` }); } catch (e) { note('снимок ' + tag + ' не вышел: ' + String(e).split('\n')[0]); } };
    const get = fn => page.evaluate(fn);
    const noOverflow = async what => { const d = await get(() => document.documentElement.scrollWidth - window.innerWidth); check('нет горизонтальной прокрутки: ' + what, d <= 1, 'запас ' + d + 'px'); };
    const playingNow = () => page.waitForFunction(() => window.scState && window.scState.playing && window.scState.pos > 2000, null, { timeout: o.playWait || 30000 }).then(() => true, () => false);

    await page.goto(BASE, { waitUntil: 'load' });
    await page.waitForSelector('#link');
    check('главная открылась', await page.title() === 'SC Client');
    await noOverflow('главная');
    await shot('01-home');

    if (o.bad) {
      await page.fill('#link', 'это не ссылка');
      await page.tap('#form button[type=submit]');
      await page.waitForSelector('#toast.show', { timeout: 3000 }).then(() => check('неверная ссылка → подсказка', true), () => check('неверная ссылка → подсказка', false));
      await page.fill('#link', '');
      await page.waitForSelector('#toast.show', { state: 'detached', timeout: 8000 }).catch(() => {});
    }

    // обычный сценарий: вставил ссылку, нажал «Слушать»
    const t0 = Date.now();
    await page.fill('#link', link);
    await page.tap('#form button[type=submit]');
    const gotRows = await page.waitForSelector('#rows .row', { timeout: 60000 }).then(() => true, () => false);
    check('появился список треков', gotRows, gotRows ? ((Date.now() - t0) / 1000).toFixed(1) + ' c' : 'за 60 c ничего');
    if (!gotRows) { await shot('02-fail'); res.statusText = await get(() => document.querySelector('#status').textContent); note('статус: ' + res.statusText); return; }
    const total = await page.locator('#rows .row').count();
    res.tracks = total;
    check('треков больше одного', total > 1, total);

    // заголовок из oEmbed
    await page.waitForFunction(() => document.querySelector('#htitle').textContent !== 'Открываю…', null, { timeout: 15000 }).catch(() => {});
    res.title = await get(() => document.querySelector('#htitle').textContent);
    res.kicker = await get(() => document.querySelector('#hkick').textContent);
    res.meta = await get(() => document.querySelector('#hmeta').textContent);
    check('название плейлиста получено (oEmbed)', res.title && res.title !== 'Открываю…' && res.title !== 'Плейлист', res.title + ' | ' + res.kicker);

    // звук: сначала как есть, потом, если телефон не дал, нажимаем play в самом виджете
    let playing = await playingNow();
    res.autoplay = playing;
    check('звук пошёл сам после нажатия «Слушать»', playing || !o.expectAuto, playing ? 'позиция ' + Math.round(await get(() => window.scState.pos)) + ' мс' : 'не пошёл');
    if (!playing) {
      note('сам звук не стартовал: нажимаю play внутри виджета, как сделал бы человек');
      await shot('03-hint');
      const sheetOpen = await get(() => document.querySelector('#sheet').classList.contains('open'));
      check('при блокировке звука открылась шторка с виджетом и подсказкой', sheetOpen);
      await sleep(1500);
      await shot('03b-hint-widget');
      const frame = page.frameLocator('#sc');
      const btn = frame.locator('.playButton, button[title="Play"], a[title="Play"]').first();
      try {
        await btn.tap({ timeout: 15000 });
      } catch (e) {
        try { await btn.click({ timeout: 8000 }); } catch (e2) {
          note('кнопку play в виджете не нашёл: ' + String(e2).split('\n')[0]);
          try { note('вид виджета: ' + (await frame.locator('body').innerHTML({ timeout: 4000 })).replace(/\s+/g, ' ').slice(0, 500)); } catch { /* нет доступа */ }
        }
      }
      playing = await playingNow();
      check('после нажатия play в виджете звук пошёл', playing || !o.critical, playing ? 'ок' : 'нет');
    }

    // экраны
    const sheetOpen = await get(() => document.querySelector('#sheet').classList.contains('open'));
    if (sheetOpen) { await shot('04-player'); await page.tap('#sclose'); await sleep(450); }
    await shot('05-list');
    await noOverflow('список');
    if (playing) {
      check('миниплеер появился', await page.locator('#mini').isVisible());
      await page.tap('#mart'); await sleep(2200);
      await shot('04-player');
      check('экран плеера открывается', await get(() => document.querySelector('#sheet').classList.contains('open')));
      res.nowTitle = await get(() => document.querySelector('#stitle').textContent);
      await noOverflow('плеер');

      // перемешать
      await page.tap('#sshuf'); check('«перемешать» включается', await page.getAttribute('#sshuf', 'aria-pressed') === 'true');
      await page.tap('#sshuf'); check('«перемешать» выключается', await page.getAttribute('#sshuf', 'aria-pressed') === 'false');
      await page.tap('#srep'); await page.tap('#srep');
      await page.tap('#sclose'); await sleep(450);

      // «Вперемешку»: включает перемешивание и сразу играет случайный трек
      await page.tap('#shuffleall');
      const shuffled = await page.waitForFunction(() => window.scState.shuffle === true && window.scState.playing, null, { timeout: 25000 }).then(() => true, () => false);
      check('«Вперемешку» включает перемешивание и играет', shuffled);
      await page.tap('#playall');
      check('«Слушать» выключает перемешивание', await get(() => window.scState.shuffle === false));

      // следующий трек
      const idx0 = await get(() => window.scState.index);
      await page.tap('#mnext');
      const moved = await page.waitForFunction(i => window.scState.index !== i, idx0, { timeout: 25000 }).then(() => true, () => false);
      check('«следующий» переключает трек', moved, idx0 + ' → ' + await get(() => window.scState.index));
      const backed = await (async () => { await sleep(600); await page.tap('#mart'); await sleep(450); const i1 = await get(() => window.scState.index); await page.evaluate(() => { window.scState.pos = 0; }); await page.tap('#sprev'); return page.waitForFunction(i => window.scState.index !== i, i1, { timeout: 25000 }).then(() => true, () => false); })();
      check('«предыдущий» возвращает трек', backed);
      await page.tap('#sclose'); await sleep(450);

      // пауза / продолжить
      await page.tap('#mplay');
      const paused = await page.waitForFunction(() => !window.scState.playing, null, { timeout: 10000 }).then(() => true, () => false);
      check('пауза работает', paused);
      await page.tap('#mplay');
      const resumed = await page.waitForFunction(() => window.scState.playing, null, { timeout: 15000 }).then(() => true, () => false);
      check('после паузы играет дальше', resumed);

      // перемотка
      await page.tap('#mart'); await sleep(450);
      const before = await get(() => ({ pos: window.scState.pos, len: window.scState.len }));
      await page.evaluate(() => { const r = document.querySelector('#seek'); r.value = '600'; r.dispatchEvent(new Event('input')); r.dispatchEvent(new Event('change')); });
      const sought = await page.waitForFunction(b => window.scState.len > 0 && window.scState.pos > b.len * 0.45, before, { timeout: 15000 }).then(() => true, () => false);
      check('перемотка двигает позицию', sought, 'было ' + Math.round(before.pos / 1000) + ' c из ' + Math.round(before.len / 1000));
      await page.tap('#sclose'); await sleep(450);
    }

    if (await get(() => document.querySelector('#sheet').classList.contains('open'))) { await page.tap('#sclose'); await sleep(450); }

    // названия у «заглушек» (после первых ~40 треков)
    await sleep(o.fillWait || 20000);
    const todo = await page.locator('#rows .row.todo').count();
    res.untitled = todo;
    check('названия дозаполнились (oEmbed)', todo <= Math.max(2, Math.floor(total * 0.1)), 'без названия ' + todo + ' из ' + total);
    await page.evaluate(() => { const l = document.querySelector('#rows'); window.scrollTo(0, l.getBoundingClientRect().top + window.scrollY + 1500); });
    await sleep(500);
    await shot('06-list-scrolled');

    // настройки и тема
    await page.tap('.tab[data-go=settings]');
    await shot('07-settings');
    await noOverflow('настройки');
    check('в настройках 8 тем', await page.locator('#themes .sw').count() === 8);
    await page.tap('#themes .sw:nth-child(8)');
    check('светлая тема применилась', await get(() => document.documentElement.dataset.theme) === '7');
    await shot('08-settings-light');
    await page.tap('.tab[data-go=list]');
    await shot('09-list-light');

    // перезагрузка: тема и «недавние» должны остаться
    await page.tap('.tab[data-go=settings]');
    await page.tap('#themes .sw:nth-child(2)');
    await page.reload({ waitUntil: 'load' });
    await page.waitForSelector('#link');
    check('тема запомнилась после перезагрузки', await get(() => document.documentElement.dataset.theme) === '1');
    const recent = await page.locator('#recent .card').count();
    check('«Недавно слушали» сохранились', recent >= 1, recent + ' шт.');
    await shot('10-home-after-reload');
    await noOverflow('главная после перезагрузки');

    // на всякий случай: нет ли заметных ошибок скриптов страницы
    const mine = res.errors.filter(e => e.startsWith('pageerror'));
    check('на странице нет необработанных ошибок', mine.length === 0, mine.join(' | '));
  } catch (e) {
    check('сценарий дошёл до конца без падения', false, String(e).split('\n').slice(0, 3).join(' '));
  } finally {
    if (browser) await browser.close().catch(() => {});
  }
}

const chromeOpts = MOCK ? {} : { channel: 'chrome', args: [] };

// 1) Android: Chrome, ссылка пользователя; 2) та же страница с длинной ссылкой; 3) iPhone: Safari (WebKit)
const only = process.env.ONLY || '';
const want = n => !only || only.split(',').includes(n);
if (want('android')) await run('android', chromium, 'Pixel 7', LINK, { launch: chromeOpts, critical: true, bad: true, playWait: 20000 });
if (LINK !== LONG && want('android-long')) await run('android-long', chromium, 'Pixel 7', LONG, { launch: chromeOpts, critical: false, fillWait: 8000 });
if (want('iphone')) await run('iphone', webkit, 'iPhone 14', LINK, { critical: false, playWait: 20000, fillWait: 10000 });

const out = summary.map(r => ({ ...r, errors: r.errors.slice(0, 12), failed: r.failed.slice(0, 12), http: [...new Set(r.http)].slice(0, 12) }));
fs.writeFileSync(`${OUT}/summary.json`, JSON.stringify(out, null, 2));
console.log('\n===== ИТОГ =====');
for (const r of out) {
  const bad = r.checks.filter(c => !c.ok);
  console.log(`${r.name} (${r.device}, ${r.browser || '?'}) треков: ${r.tracks ?? '—'}, звук сам: ${r.autoplay}, проверок ${r.checks.length}, не прошло ${bad.length}`);
  for (const c of bad) console.log('   ✗', c.what, c.detail);
  for (const n of r.notes) console.log('   •', n);
  for (const e of r.errors.slice(0, 5)) console.log('   !', e);
  for (const f of r.failed.slice(0, 5)) console.log('   ⨯ запрос:', f);
  for (const f of r.http.slice(0, 6)) console.log('   ⚠ ответ:', f);
}
const critical = out.filter(r => r.critical).flatMap(r => r.checks.filter(c => !c.ok));
process.exit(critical.length ? 1 : 0);

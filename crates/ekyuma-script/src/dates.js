// Dates as a browser writes them: `Intl.DateTimeFormat`, the `toLocale…` methods of `Date`, and the
// written forms `Date` reads. English only: American (`en-US`, also what an unknown locale gets), the
// day-first shape other English locales use, and what `en-CA`, `en-ZA`, `en-AU` and `en-IN` change. The run has one time zone, UTC unless
// it was given another. `zone.rs` holds the rules of every zone.
(function (g) {
  'use strict';
  const zoneAt = g.__dateBridge;
  delete g.__dateBridge;

  const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
  const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
  // The long names of the zones people most often see. Others are written as `GMT+3`.
  const LONG = [
    [/^UTC$/, { 0: 'Coordinated Universal Time' }],
    [/^Africa\/(Kampala|Nairobi|Dar_es_Salaam|Addis_Ababa|Mogadishu)$/, { 10800: 'East Africa Time' }],
    [/^Africa\/(Lagos|Kinshasa|Douala|Luanda)$/, { 3600: 'West Africa Standard Time' }],
    [/^Africa\/(Kigali|Lusaka|Harare|Maputo|Blantyre|Gaborone|Lubumbashi|Bujumbura)$/, { 7200: 'Central Africa Time' }],
    [/^Africa\/Johannesburg$/, { 7200: 'South Africa Standard Time' }],
    [/^Africa\/(Accra|Abidjan|Dakar)$/, { 0: 'Greenwich Mean Time' }],
    [/^America\/(New_York|Toronto|Detroit)$/, { '-18000': 'Eastern Standard Time', '-14400': 'Eastern Daylight Time' }],
    [/^America\/Chicago$/, { '-21600': 'Central Standard Time', '-18000': 'Central Daylight Time' }],
    [/^America\/Denver$/, { '-25200': 'Mountain Standard Time', '-21600': 'Mountain Daylight Time' }],
    [/^America\/(Los_Angeles|Vancouver)$/, { '-28800': 'Pacific Standard Time', '-25200': 'Pacific Daylight Time' }],
    [/^Europe\/London$/, { 0: 'Greenwich Mean Time', 3600: 'British Summer Time' }],
    [/^Europe\/(Paris|Berlin|Madrid|Rome|Amsterdam|Brussels|Stockholm|Warsaw|Vienna|Zurich)$/, { 3600: 'Central European Standard Time', 7200: 'Central European Summer Time' }],
    [/^Asia\/(Kolkata|Calcutta)$/, { 19800: 'India Standard Time' }],
    [/^Asia\/Dubai$/, { 14400: 'Gulf Standard Time' }],
    [/^Asia\/Tokyo$/, { 32400: 'Japan Standard Time' }],
    [/^Asia\/Shanghai$/, { 28800: 'China Standard Time' }],
  ];
  const NativeDate = g.Date;
  const pad = (n, w = 2) => String(n).padStart(w, '0');

  // The locale to write in, and the hour cycle the tag asks for (`-u-hc-h23`), if it does.
  const localeOf = (locales) => {
    if (locales === null) throw new TypeError('locales cannot be null');
    for (const given of locales === undefined ? [] : [].concat(locales)) {
      if (typeof given !== 'string' && (typeof given !== 'object' || given === null)) throw new TypeError('a locale is a string');
      const tag = String(given);
      if (!/^[a-zA-Z]{2,8}(-[a-zA-Z0-9]{1,8})*$/.test(tag)) throw new RangeError('Incorrect locale information provided');
      const [language, ...rest] = tag.toLowerCase().split('-');
      if (language !== 'en') continue;
      // Past a single letter are extensions, not the region.
      const single = rest.findIndex((part) => part.length === 1);
      const region = (single < 0 ? rest : rest.slice(0, single)).find((part) => /^([a-z]{2}|\d{3})$/.test(part));
      const at = rest.indexOf('hc');
      const cycle = single >= 0 && at > single && /^h(11|12|23|24)$/.test(rest[at + 1]) ? rest[at + 1] : undefined;
      return [region && region !== 'us' ? 'en-' + region.toUpperCase() : 'en-US', cycle];
    }
    return ['en-US', undefined];
  };
  const american = (locale) => locale === 'en-US';
  const twelveHour = (locale) => ['en-US', 'en-IN', 'en-AU', 'en-NZ', 'en-CA', 'en-PH', 'en-PK'].includes(locale);

  const gmt = (offset, long) => {
    if (!offset) return 'GMT';
    const a = Math.abs(offset);
    const h = Math.floor(a / 3600);
    const m = Math.floor(a / 60) % 60;
    return 'GMT' + (offset < 0 ? '-' : '+') + (long ? pad(h) + ':' + pad(m) : h + (m ? ':' + pad(m) : ''));
  };
  const zoneName = (locale, zone, offset, abbreviation, long) => {
    if (long) {
      const entry = LONG.find(([name]) => name.test(zone));
      return (entry && entry[1][offset]) || gmt(offset, true);
    }
    if (zone === 'UTC') return 'UTC';
    // Letters are written where the locale knows them: American zones in America, and so on.
    const known = american(locale) ? /^America\/|^Pacific\/Honolulu$/ : locale === 'en-GB' ? /^Europe\/|^Africa\/(Accra|Abidjan|Dakar)$/ : ['en-UG', 'en-KE', 'en-TZ'].includes(locale) ? /^Africa\/(Kampala|Nairobi|Dar_es_Salaam)$/ : null;
    return known && known.test(zone) && /^[A-Z]{2,5}$/.test(abbreviation) ? abbreviation : gmt(offset, false);
  };

  const CHOICES = {
    weekday: ['narrow', 'short', 'long'], era: ['narrow', 'short', 'long'], year: ['2-digit', 'numeric'],
    month: ['2-digit', 'numeric', 'narrow', 'short', 'long'], day: ['2-digit', 'numeric'],
    hour: ['2-digit', 'numeric'], minute: ['2-digit', 'numeric'], second: ['2-digit', 'numeric'],
    timeZoneName: ['short', 'long', 'shortOffset', 'longOffset', 'shortGeneric', 'longGeneric'],
    dateStyle: ['full', 'long', 'medium', 'short'], timeStyle: ['full', 'long', 'medium', 'short'],
    hourCycle: ['h11', 'h12', 'h23', 'h24'],
  };
  const DATE_FIELDS = ['weekday', 'year', 'month', 'day'];
  const TIME_FIELDS = ['hour', 'minute', 'second', 'fractionalSecondDigits'];

  // What to write, from the options. `wanted` is what a `Date` method asks for when the options
  // name none of it: 'date', 'time' or 'any' (date and time).
  const resolve = (locales, options, wanted, method) => {
    const [locale, asked] = localeOf(locales);
    if (options === null) throw new TypeError('options cannot be null');
    const given = options === undefined ? {} : Object(options);
    const fields = {};
    for (const name of Object.keys(CHOICES)) {
      const value = given[name];
      if (value === undefined) continue;
      if (!CHOICES[name].includes(String(value))) throw new RangeError('Value ' + value + ' is not allowed for ' + name);
      fields[name] = String(value);
    }
    if (given.fractionalSecondDigits !== undefined) {
      const n = Number(given.fractionalSecondDigits);
      if (!(n >= 1 && n <= 3)) throw new RangeError('fractionalSecondDigits is out of range');
      fields.fractionalSecondDigits = Math.floor(n);
    }
    const found = zoneAt(given.timeZone === undefined ? '' : String(given.timeZone), 0);
    if (!found || (given.timeZone !== undefined && !String(given.timeZone))) throw new RangeError('Invalid time zone specified: ' + given.timeZone);
    let { dateStyle, timeStyle } = fields;
    const named = DATE_FIELDS.concat(TIME_FIELDS).some((n) => fields[n] !== undefined);
    if ((dateStyle || timeStyle) && (named || fields.timeZoneName)) throw new TypeError('dateStyle and timeStyle cannot be mixed with other date fields');
    if (method && wanted === 'date' && timeStyle) throw new TypeError('timeStyle cannot be used for a date');
    if (method && wanted === 'time' && dateStyle) throw new TypeError('dateStyle cannot be used for a time');
    const us = american(locale);
    const styled = !!(dateStyle || timeStyle);
    if (dateStyle === 'full') Object.assign(fields, { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' });
    if (dateStyle === 'long') Object.assign(fields, { year: 'numeric', month: 'long', day: 'numeric' });
    if (dateStyle === 'medium') Object.assign(fields, { year: 'numeric', month: 'short', day: 'numeric' });
    if (dateStyle === 'short') {
      Object.assign(fields, us || locale === 'en-AU' ? { year: '2-digit', month: 'numeric', day: 'numeric' }
        : { year: locale === 'en-IN' ? '2-digit' : 'numeric', month: '2-digit', day: '2-digit' });
    }
    if (timeStyle) Object.assign(fields, { hour: us || twelveHour(locale) ? 'numeric' : '2-digit', minute: '2-digit' });
    if (timeStyle && timeStyle !== 'short') fields.second = '2-digit';
    if (timeStyle === 'full') fields.timeZoneName = 'long';
    if (timeStyle === 'long') fields.timeZoneName = 'short';
    if (!styled) {
      const hasDate = DATE_FIELDS.some((n) => fields[n] !== undefined);
      const hasTime = TIME_FIELDS.some((n) => fields[n] !== undefined);
      // `toLocaleDateString` writes a date even when only times are asked for.
      const addDate = wanted === 'time' ? false : method && wanted === 'date' ? !hasDate : !hasDate && !hasTime;
      const addTime = wanted === 'time' ? !hasTime : wanted === 'any' && !hasDate && !hasTime;
      if (addDate) Object.assign(fields, { year: 'numeric', month: 'numeric', day: 'numeric' });
      if (addTime) Object.assign(fields, { hour: us || twelveHour(locale) ? 'numeric' : '2-digit', minute: '2-digit', second: '2-digit' });
    }
    let cycle = fields.hourCycle || asked || (twelveHour(locale) ? 'h12' : 'h23');
    const twelve = given.hour12 === undefined ? undefined : !!given.hour12;
    if (twelve !== undefined) cycle = twelve ? 'h12' : 'h23';
    return { locale, zone: found[0], fields, cycle, dateStyle, timeStyle };
  };

  const timeOf = (value) => {
    const t = value === undefined ? NativeDate.now() : Number(value);
    if (!Number.isFinite(t) || Math.abs(t) > 8.64e15) throw new RangeError('Invalid time value');
    return Math.trunc(t);
  };

  const parts = (how, t) => {
    const { locale, fields: f, cycle } = how;
    const [, offset, abbreviation] = zoneAt(how.zone, Math.floor(t / 1000));
    const at = new NativeDate(t + offset * 1000);
    const us = american(locale);
    const year = at.getUTCFullYear();
    const month = at.getUTCMonth();
    const day = at.getUTCDate();
    const out = [];
    const add = (type, value) => out.push({ type, value: String(value) });
    const text = (value) => add('literal', value);
    const named = (list, i, width) => (width === 'long' ? list[i] : width === 'short' ? list[i].slice(0, 3) : list[i].slice(0, 1));
    const two = (n, width) => (width === '2-digit' ? pad(n) : String(n));
    const addYear = () => add('year', f.year === '2-digit' ? pad(year % 100) : year <= 0 ? 1 - year : year);

    const worded = f.month === 'long' || f.month === 'short' || f.month === 'narrow';
    // Canada and South Africa write a date in figures year first.
    const yearFirst = locale === 'en-CA' ? '-' : locale === 'en-ZA' ? '/' : '';
    // South Africa pads the day beside a written month.
    const paddedDay = locale === 'en-ZA' && (f.month === 'short' || how.dateStyle);
    if (f.weekday) {
      add('weekday', named(DAYS, at.getUTCDay(), f.weekday));
      // The day-first shape puts no comma before a short date with no year.
      const bare = (locale === 'en-GB' && worded && !f.year) || (locale === 'en-AU' && f.weekday === 'long' && !how.dateStyle);
      if (f.month || f.day || f.year) text(bare ? ' ' : ', ');
    }
    if (worded) {
      const addMonth = () => add('month', named(MONTHS, month, f.month));
      if (us || locale === 'en-CA') {
        addMonth();
        if (f.day) { text(' '); add('day', two(day, f.day)); }
        if (f.year) { text(f.day ? ', ' : ' '); addYear(); }
      } else {
        if (f.day) { add('day', paddedDay ? pad(day) : two(day, f.day)); text(' '); }
        addMonth();
        if (f.year) { text(' '); addYear(); }
      }
    } else {
      // Outside America a numeric day or month next to another field is written with two digits.
      const many = [f.year, f.month, f.day].filter(Boolean).length > 1;
      const short = locale === 'en-AU' && (!f.year || how.dateStyle === 'short');
      const plain = locale === 'en-IN' && f.year;
      const wide = (width) => (!us && many && !plain && !short ? '2-digit' : width);
      const names = us || (yearFirst && !f.year) ? ['month', 'day', 'year'] : yearFirst ? ['year', 'month', 'day'] : ['day', 'month', 'year'];
      const order = names.filter((n) => f[n]);
      order.forEach((name, i) => {
        if (i) text(locale === 'en-CA' ? '-' : '/');
        if (name === 'year') addYear();
        else add(name, two(name === 'month' ? month + 1 : day, wide(f[name])));
      });
    }

    const timed = f.hour || f.minute || f.second || f.fractionalSecondDigits;
    const dated = out.length > 0;
    if (timed) {
      if (dated) text(f.month === 'long' ? ' at ' : f.month || f.day || f.year ? ', ' : ' ');
      const h = at.getUTCHours();
      const half = cycle === 'h11' || cycle === 'h12';
      if (f.hour) {
        const shown = cycle === 'h12' ? h % 12 || 12 : cycle === 'h11' ? h % 12 : cycle === 'h24' ? h || 24 : h;
        const padded = f.hour === '2-digit' || (!half && !(f.minute && how.timeStyle === undefined && !us));
        add('hour', padded ? pad(shown) : String(shown));
      }
      const addMinute = f.minute !== undefined;
      if (addMinute) { if (f.hour) text(':'); add('minute', f.hour || f.second ? pad(at.getUTCMinutes()) : two(at.getUTCMinutes(), f.minute)); }
      if (f.second) { if (addMinute || f.hour) text(':'); add('second', addMinute || f.hour ? pad(at.getUTCSeconds()) : two(at.getUTCSeconds(), f.second)); }
      if (f.fractionalSecondDigits) {
        if (f.second) text('.');
        add('fractionalSecond', pad(at.getUTCMilliseconds(), 3).slice(0, f.fractionalSecondDigits));
      }
      const periods = us ? ['AM', 'PM'] : locale === 'en-CA' ? ['a.m.', 'p.m.'] : ['am', 'pm'];
      if (f.hour && half) { text(' '); add('dayPeriod', periods[h < 12 ? 0 : 1]); }
    }
    if (f.timeZoneName) {
      const long = f.timeZoneName.startsWith('long');
      if (out.length) text(timed ? ' ' : ', ');
      add('timeZoneName', f.timeZoneName.endsWith('Offset') ? gmt(offset, long) : zoneName(locale, how.zone, offset, abbreviation, long));
    }
    return out;
  };
  const write = (how, t) => parts(how, t).map((p) => p.value).join('');

  const made = new WeakMap();
  const howOf = (it) => {
    const how = made.get(it);
    if (!how) throw new TypeError('this is not a DateTimeFormat');
    return how;
  };
  function DateTimeFormat(locales, options) {
    if (!new.target) return new DateTimeFormat(locales, options);
    made.set(this, resolve(locales, options, 'date'));
    let bound;
    // `format` can be handed on by itself, as `dates.map(f.format)` does.
    Object.defineProperty(this, 'format', { configurable: true, get: () => bound || (bound = (d) => write(howOf(this), timeOf(d))) });
  }
  const methods = {
    formatToParts(d) { return parts(howOf(this), timeOf(d)); },
    formatRange(a, b) {
      if (a === undefined || b === undefined) throw new TypeError('a range needs two dates');
      const how = howOf(this);
      const from = write(how, timeOf(a));
      const to = write(how, timeOf(b));
      return from === to ? from : from + ' – ' + to;
    },
    formatRangeToParts(a, b) { return [{ type: 'literal', value: this.formatRange(a, b), source: 'shared' }]; },
    resolvedOptions() {
      const how = howOf(this);
      const out = { locale: how.locale, calendar: 'gregory', numberingSystem: 'latn', timeZone: how.zone };
      if (how.fields.hour) Object.assign(out, { hourCycle: how.cycle, hour12: how.cycle === 'h11' || how.cycle === 'h12' });
      if (how.dateStyle || how.timeStyle) {
        if (how.dateStyle) out.dateStyle = how.dateStyle;
        if (how.timeStyle) out.timeStyle = how.timeStyle;
      } else {
        for (const name of DATE_FIELDS.concat(TIME_FIELDS, 'timeZoneName')) if (how.fields[name] !== undefined) out[name] = how.fields[name];
      }
      return out;
    },
  };
  for (const [name, value] of Object.entries(methods)) Object.defineProperty(DateTimeFormat.prototype, name, { value, writable: true, configurable: true });
  Object.defineProperty(DateTimeFormat, 'supportedLocalesOf', { value: (l) => [].concat(l || []).map(String).filter((tag) => /^en\b/i.test(tag)), writable: true, configurable: true });
  g.Intl.DateTimeFormat = DateTimeFormat;

  const locale = (wanted) => function (locales, options) {
    const t = NativeDate.prototype.getTime.call(this);
    return Number.isNaN(t) ? 'Invalid Date' : write(resolve(locales, options, wanted, true), t);
  };
  for (const [name, wanted] of [['toLocaleDateString', 'date'], ['toLocaleTimeString', 'time'], ['toLocaleString', 'any']]) {
    Object.defineProperty(NativeDate.prototype, name, { configurable: true, writable: true, value: locale(wanted) });
  }

  // ---- the written forms browsers read and the engine does not
  const WORD = 'jan feb mar apr may jun jul aug sep oct nov dec'.split(' ');
  const monthOf = (word) => {
    const i = WORD.indexOf(word.slice(0, 3).toLowerCase());
    return i >= 0 && MONTHS[i].toLowerCase().startsWith(word.toLowerCase().replace(/^sept$/, 'sep')) ? i : -1;
  };
  const CLOCK = '(?:[ ,]+(\\d{1,2}):(\\d\\d)(?::(\\d\\d)(?:\\.(\\d+))?)?(?: ?([ap])\\.?m\\.?)?)?(?: ?(Z|GMT|UTC)?(?:([+-])(\\d\\d):?(\\d\\d))?)?$';
  const FORMS = [
    // Mar 5, 2026
    [new RegExp('^([a-z]+)\\.? (\\d{1,2}),? (\\d{4})' + CLOCK, 'i'), (m) => [m[3], monthOf(m[1]), m[2]]],
    // March 2026
    [new RegExp('^([a-z]+)\\.? (\\d{4})' + CLOCK, 'i'), (m) => [m[2], monthOf(m[1]), 1]],
    // 5 March 2026, 5-Mar-2026
    [new RegExp('^(\\d{1,2})[ -]([a-z]+)\\.?[ ,-]+(\\d{4})' + CLOCK, 'i'), (m) => [m[3], monthOf(m[2]), m[1]]],
    // 2026/03/05, 2026-3-5
    [new RegExp('^(\\d{4})[/-](\\d{1,2})[/-](\\d{1,2})' + CLOCK, 'i'), (m) => [m[1], m[2] - 1, m[3]]],
    // 3/5/2026, 03-05-2026, 3/5/26
    [new RegExp('^(\\d{1,2})[/-](\\d{1,2})[/-](\\d{4}|\\d\\d)' + CLOCK, 'i'), (m) => [m[3].length > 2 ? m[3] : Number(m[3]) + (m[3] < 50 ? 2000 : 1900), m[1] - 1, m[2]]],
  ];
  const written = (text) => {
    // Without a weekday before it or a zone's name in brackets after it.
    const s = text.trim().replace(/^(sun|mon|tue|wed|thu|fri|sat)[a-z]*,? +/i, '').replace(/ *\([^()]*\)$/, '').replace(/ +/g, ' ');
    for (const [form, date] of FORMS) {
      const m = form.exec(s);
      if (!m) continue;
      const [year, month, day] = date(m).map(Number);
      // The clock's groups are the last nine, however many the date before it has.
      const [hour, minute, second, fraction, half, utc, sign, zh, zm] = m.slice(-9);
      let h = Number(hour || 0);
      if (half) { if (h < 1 || h > 12) return NaN; h = h % 12 + (half.toLowerCase() === 'p' ? 12 : 0); }
      const min = Number(minute || 0);
      const sec = Number(second || 0);
      const ms = fraction ? Number((fraction + '00').slice(0, 3)) : 0;
      if (month < 0 || month > 11 || day < 1 || day > 31 || h > 24 || min > 59 || sec > 59) return NaN;
      if (utc || sign) {
        const offset = sign ? (sign === '-' ? -1 : 1) * (Number(zh) * 60 + Number(zm)) * 60000 : 0;
        return NativeDate.UTC(year, month, day, h, min, sec, ms) - offset;
      }
      const local = new NativeDate(2000, 0, 1, h, min, sec, ms);
      local.setFullYear(year, month, day);
      return local.getTime();
    }
    return NaN;
  };
  // A space for the `T`, and any number of fraction digits, as SQLite and many servers write them.
  const fix = (v) => {
    const m = /^(\d{4}-\d\d-\d\d)[T ](\d\d:\d\d(?::\d\d)?)(?:\.(\d+))?(Z|[+-]\d\d:?\d\d)?$/.exec(v);
    return m ? m[1] + 'T' + m[2] + (m[3] ? '.' + (m[3] + '00').slice(0, 3) : '') + (m[4] || '').replace(/^([+-]\d\d)(\d\d)$/, '$1:$2') : v;
  };
  const parse = (v) => {
    const text = String(v);
    const t = NativeDate.parse(fix(text));
    return Number.isNaN(t) && text.length < 100 ? written(text) : t;
  };
  const PatchedDate = new Proxy(NativeDate, {
    construct(target, args, newTarget) {
      return Reflect.construct(target, args.length === 1 && typeof args[0] === 'string' ? [parse(args[0])] : args, newTarget === PatchedDate ? target : newTarget);
    },
    get(target, key, receiver) { return key === 'parse' ? parse : Reflect.get(target, key, receiver); },
  });
  Object.defineProperty(NativeDate.prototype, 'constructor', { value: PatchedDate, writable: true, configurable: true });
  g.Date = PatchedDate;
})(globalThis);

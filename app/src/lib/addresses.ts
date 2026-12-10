/**
 * Sign-in addresses are never shown in full, to anyone. A member sees their own
 * sessions with the host part hidden: enough to spot a network they do not
 * recognise, not enough to say where they are (DESIGN-HANDOFF-V3, decision 1).
 */

const HIDDEN_V4 = '•••';
const HIDDEN_V6 = '••••';

/** `203.0.113.7` → `203.0.•••.•••`; `2001:db8::1` → `2001:db8:••••:••••`. Anything else → `null`. */
export function maskAddress(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const value = raw.trim().replace(/^\[|\]$/g, '').replace(/%.*$/, '');
  const v4 = ipv4Octets(value);
  if (v4) return `${v4[0]}.${v4[1]}.${HIDDEN_V4}.${HIDDEN_V4}`;
  const groups = ipv6Groups(value);
  if (!groups) return null;
  const [g0 = 0, g1 = 0, , , , g5 = 0, g6 = 0] = groups;
  // IPv4-mapped IPv6 (`::ffff:198.51.100.4`) is an IPv4 address.
  if (groups.slice(0, 5).every((g) => g === 0) && g5 === 0xffff) return `${g6 >> 8}.${g6 & 0xff}.${HIDDEN_V4}.${HIDDEN_V4}`;
  return `${g0.toString(16)}:${g1.toString(16)}:${HIDDEN_V6}:${HIDDEN_V6}`;
}

function ipv4Octets(value: string): [number, number, number, number] | null {
  const parts = value.split('.');
  if (parts.length !== 4 || !parts.every((p) => /^\d{1,3}$/.test(p) && Number(p) <= 255)) return null;
  const [a = 0, b = 0, c = 0, d = 0] = parts.map(Number);
  return [a, b, c, d];
}

const hextets = (part: string) => (part === '' ? [] : part.split(':'));

/** The eight 16-bit groups of an IPv6 address, with `::` expanded and a trailing dotted quad folded in. */
function ipv6Groups(value: string): number[] | null {
  if (!value.includes(':')) return null;
  let text = value;
  const tail: number[] = [];
  const lastColon = text.lastIndexOf(':');
  const quad = ipv4Octets(text.slice(lastColon + 1));
  if (quad) {
    const [a, b, c, d] = quad;
    tail.push((a << 8) | b, (c << 8) | d);
    text = `${text.slice(0, lastColon + 1)}0`;
  }
  const halves = text.split('::');
  if (halves.length > 2) return null;
  const [first = '', second = ''] = halves;
  const head = hextets(first);
  const rest = halves.length === 2 ? hextets(second) : [];
  if (![...head, ...rest].every((g) => /^[0-9a-f]{1,4}$/i.test(g))) return null;
  const width = 8 - (tail.length ? 1 : 0);
  const missing = width - head.length - rest.length;
  if (halves.length === 1 ? missing !== 0 : missing < 1) return null;
  const groups = [...head, ...Array<string>(halves.length === 2 ? missing : 0).fill('0'), ...rest].map((g) => parseInt(g, 16));
  if (tail.length) groups.splice(groups.length - 1, 1, ...tail);
  return groups.length === 8 ? groups : null;
}

export type DevicePlatform = 'windows' | 'linux' | 'macos' | 'android' | 'ios' | 'unknown';

/** A short device name from an untrusted user agent. The raw text stays available for a tooltip. */
export function describeUserAgent(ua: string | null | undefined): { name: string; platform: DevicePlatform } {
  if (!ua) return { name: 'Unknown device', platform: 'unknown' };
  const platform: DevicePlatform = /Android/i.test(ua) ? 'android'
    : /iPhone|iPad|iOS/i.test(ua) ? 'ios'
      : /Windows/i.test(ua) ? 'windows'
        : /Mac OS X|Macintosh/i.test(ua) ? 'macos'
          : /Linux|X11/i.test(ua) ? 'linux' : 'unknown';
  const app = /Edg\//.test(ua) ? 'Edge'
      : /Firefox\//.test(ua) ? 'Firefox'
        : /Chrome\/|Chromium\//.test(ua) ? 'Chrome'
          : /Safari\//.test(ua) ? 'Safari' : null;
  const os = { windows: 'Windows', macos: 'macOS', linux: 'Linux', android: 'Android', ios: 'iOS', unknown: null }[platform];
  const name = app && os ? `${app} on ${os}` : app ?? os ?? 'Unknown device';
  return { name, platform };
}

import { originOf } from '@/services/http/scopedId';

/**
 * Channel links are the client's own format, `<server>/channel/<id>`: the server serves this app
 * at any page path, so opening one loads the app, which opens the channel.
 */
export function channelLink(channelId: string, pageOrigin: string): string {
  const origin = originOf(channelId);
  const id = origin ? channelId.slice(origin.length + 1) : channelId;
  return `${origin ?? pageOrigin}/channel/${encodeURIComponent(id)}`;
}

/** A channel link opened as a page of the server that served this app. */
export function channelFromLocation(pathname: string, origin: string): string | null {
  const match = /^\/channel\/([^/]+)\/?$/.exec(pathname);
  return match?.[1] ? `${origin}|${decodeURIComponent(match[1])}` : null;
}

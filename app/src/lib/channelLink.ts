import { originOf } from '@/services/http/scopedId';

/**
 * Channel links are the client's own format, `<server>/channel/<id>`: the server serves this app
 * at any page path, so opening one loads the app, which opens the channel.
 */
/** A path segment decoded, or `null` when it isn't valid URL encoding (a mistyped link opens nothing). */
const decoded = (part: string): string | null => {
  try { return decodeURIComponent(part); } catch { return null; }
};

export function channelLink(channelId: string, pageOrigin: string): string {
  const origin = originOf(channelId);
  const id = origin ? channelId.slice(origin.length + 1) : channelId;
  return `${origin ?? pageOrigin}/channel/${encodeURIComponent(id)}`;
}

/** A channel link opened as a page of the server that served this app. */
export function channelFromLocation(pathname: string, origin: string): string | null {
  const match = /^\/channel\/([^/]+)\/?$/.exec(pathname);
  const id = match?.[1] ? decoded(match[1]) : null;
  return id ? `${origin}|${id}` : null;
}

const bare = (id: string) => {
  const origin = originOf(id);
  return origin ? id.slice(origin.length + 1) : id;
};

/** A forum post's permalink, `<server>/channel/<channel>/post/<post>`: opening it opens the topic at that post. */
export function postLink(channelId: string, postId: string, pageOrigin: string): string {
  return `${channelLink(channelId, pageOrigin)}/post/${encodeURIComponent(bare(postId))}`;
}

/** A post link opened as a page of the server that served this app. */
export function postFromLocation(pathname: string, origin: string): { channelId: string; postId: string } | null {
  const match = /^\/channel\/([^/]+)\/post\/([^/]+)\/?$/.exec(pathname);
  const channelId = match?.[1] ? decoded(match[1]) : null;
  const postId = match?.[2] ? decoded(match[2]) : null;
  return channelId && postId ? { channelId: `${origin}|${channelId}`, postId: `${origin}|${postId}` } : null;
}

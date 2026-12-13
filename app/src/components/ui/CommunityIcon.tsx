import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import type { Id } from '@/types/models';
import { services } from '@/services/container';
import { qk } from '@/hooks/queries';
import { useObjectUrl } from '@/lib/objectUrl';
import { Avatar } from './primitives';

/** A community's or game group's custom icon, or its initials when it has none (or the image will not load). Decorative: name the control around it. */
export function CommunityIcon({ name, iconId, size = 24 }: { name: string; iconId?: Id | null; size?: number }) {
  const image = useQuery({ queryKey: qk.icon(iconId ?? ''), queryFn: () => services().files.iconImage(iconId as Id), enabled: !!iconId, staleTime: Infinity, gcTime: 5 * 60_000 });
  const url = useObjectUrl(iconId ? image.data : undefined);
  const [broken, setBroken] = useState<string>();
  if (!iconId || !url || broken === url) return <Avatar name={name} size={size} />;
  return <img className="mu-avatar" src={url} alt="" aria-hidden width={size} height={size} style={{ width: size, height: size, objectFit: 'cover' }} onError={() => setBroken(url)} />;
}

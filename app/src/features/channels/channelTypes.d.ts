import { type LucideIcon } from 'lucide-react';
import type { ChannelType } from '@/types/models';
/** One icon and label per channel type, used everywhere a channel is shown. */
export declare const CHANNEL_TYPE_META: Record<ChannelType, {
    icon: LucideIcon;
    label: string;
}>;
export declare const DM_ICON: LucideIcon;

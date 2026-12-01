import { AudioLines, BookOpen, Calendar, CalendarCheck, CheckSquare, ClipboardList, FileText, Gavel, Hand, Hash, Image, ListChecks, Megaphone, MessageSquare, MessagesSquare, Tv, User, Users, Vote, type LucideIcon } from 'lucide-react';
import type { ChannelType } from '@/types/models';

/** One icon and label per channel type, used everywhere a channel is shown. */
export const CHANNEL_TYPE_META: Record<ChannelType, { icon: LucideIcon; label: string }> = {
  text: { icon: Hash, label: 'Text' },
  announcement: { icon: Megaphone, label: 'Announcements' },
  forum: { icon: MessagesSquare, label: 'Forum' },
  voice: { icon: AudioLines, label: 'Voice' },
  stream: { icon: Tv, label: 'Stream' },
  welcome: { icon: Hand, label: 'Welcome' },
  rules: { icon: Gavel, label: 'Rules' },
  calendar: { icon: Calendar, label: 'Calendar' },
  scheduling: { icon: CalendarCheck, label: 'Scheduling' },
  application: { icon: ClipboardList, label: 'Application' },
  form: { icon: ListChecks, label: 'Form' },
  poll: { icon: Vote, label: 'Polls' },
  blog: { icon: FileText, label: 'Blog' },
  media: { icon: Image, label: 'Media' },
  list: { icon: CheckSquare, label: 'Tasks' },
  documents: { icon: BookOpen, label: 'Documents' },
  dm: { icon: User, label: 'Direct message' },
  'group-dm': { icon: Users, label: 'Group message' },
};
export const DM_ICON = MessageSquare;

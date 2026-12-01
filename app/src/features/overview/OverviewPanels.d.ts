import type { NotificationKind } from '@/types/models';
export declare function NotificationsPanel({ kinds, title }: {
    kinds?: NotificationKind[];
    title?: string;
}): import("react").JSX.Element;
export declare const ActivityPanel: () => import("react").JSX.Element;
export declare const InvitationsPanel: () => import("react").JSX.Element;
export declare const AnnouncementsWidget: () => import("react").JSX.Element;
export declare const MyTasksPanel: () => import("react").JSX.Element;
export declare function UnreadPanel(): import("react").JSX.Element;
export declare function UpcomingEventsPanel(): import("react").JSX.Element;
export declare function ActiveVoicePanel(): import("react").JSX.Element;
export declare function LiveNowPanel(): import("react").JSX.Element;
export declare function FriendsPanel(): import("react").JSX.Element;
export declare function MembersPanel(): import("react").JSX.Element;

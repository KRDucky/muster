import type { Channel } from '@/types/models';
export declare function AnnouncementView({ channel }: {
    channel: Channel;
}): import("react").JSX.Element;
/** Welcome, rules and blog channels render a document owned by the channel. */
export declare function PageView({ channel }: {
    channel: Channel;
}): import("react").JSX.Element;
export declare function MediaView({ channel }: {
    channel: Channel;
}): import("react").JSX.Element;
export declare function ForumView({ channel }: {
    channel: Channel;
}): import("react").JSX.Element;
export declare function TaskListView({ channelId }: {
    channelId: string | null;
}): import("react").JSX.Element;
export declare function PollView({ channel }: {
    channel: Channel;
}): import("react").JSX.Element;
/** Application questionnaires and forms: one schema-driven renderer with validation from the service. */
export declare function FormView({ channel }: {
    channel: Channel;
}): import("react").JSX.Element;
export declare function MemberAvatarList({ ids }: {
    ids: string[];
}): import("react").JSX.Element;

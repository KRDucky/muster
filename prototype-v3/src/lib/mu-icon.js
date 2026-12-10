/* <mu-icon name="material_name" size="16"> — renders a Lucide icon for a Material Symbols name.
   The V2 prototype data uses Material names; production uses lucide-react with the same mapping. */
(function () {
  const MAP = {
    notes: 'NotebookText', rule: 'ListChecks', account_tree: 'Network', video_library: 'Clapperboard', grid_on: 'Grid3x3', event_note: 'CalendarDays', edit_document: 'FilePen', toc: 'ListTree', comment: 'MessageSquare', lock_reset: 'KeyRound', straighten: 'Ruler', format_size: 'Type', network_check: 'Activity', assignment_ind: 'ClipboardList', ballot: 'Vote', assignment_turned_in: 'ClipboardCheck', format_h1: 'Heading1', format_h2: 'Heading2', table_chart: 'Table', code_blocks: 'SquareCode', first_page: 'ChevronFirst', last_page: 'ChevronLast', vertical_align_top: 'ArrowUpToLine', vertical_align_bottom: 'ArrowDownToLine', view_compact: 'LayoutList', accessibility_new: 'PersonStanding',
    menu: 'Menu', unfold_more: 'ChevronsUpDown', unfold_less: 'ChevronsDownUp', expand_more: 'ChevronDown', expand_less: 'ChevronUp',
    search: 'Search', remove: 'Minus', crop_square: 'Square', close: 'X', dashboard_customize: 'LayoutDashboard', dashboard: 'LayoutDashboard',
    space_dashboard: 'LayoutGrid', widgets: 'Blocks', save: 'Save', restart_alt: 'RotateCcw', lock: 'Lock', lock_open: 'LockOpen',
    open_in_new: 'ExternalLink', desktop_windows: 'Monitor', add: 'Plus', add_circle: 'CirclePlus', chevron_right: 'ChevronRight',
    chevron_left: 'ChevronLeft', subdirectory_arrow_right: 'CornerDownRight', subdirectory_arrow_left: 'CornerDownLeft', draft: 'FileText',
    download: 'Download', upload: 'Upload', forum: 'MessagesSquare', send: 'Send', campaign: 'Megaphone', videocam: 'Video',
    videocam_off: 'VideoOff', video_call: 'Video', record_voice_over: 'AudioLines', volume_up: 'Volume2', volume_off: 'VolumeX',
    picture_in_picture_alt: 'PictureInPicture2', fullscreen: 'Maximize', fullscreen_exit: 'Minimize', open_in_full: 'Maximize2',
    close_fullscreen: 'Minimize2', auto_awesome: 'Sparkles', play_circle: 'CirclePlay', play_arrow: 'Play', pause: 'Pause', stop: 'Square',
    mic: 'Mic', mic_off: 'MicOff', mic_none: 'Mic', arrow_upward: 'ArrowUp', arrow_downward: 'ArrowDown', arrow_back: 'ArrowLeft',
    arrow_forward: 'ArrowRight', check_circle: 'CircleCheck', check: 'Check', done: 'Check', done_all: 'CheckCheck', call_end: 'PhoneOff',
    call: 'Phone', sports_esports: 'Gamepad2', error: 'CircleAlert', warning: 'TriangleAlert', info: 'Info', help: 'CircleHelp',
    account_circle: 'CircleUserRound', add_link: 'Link', link: 'Link2', link_off: 'Link2Off', add_reaction: 'SmilePlus', mood: 'Smile',
    admin_panel_settings: 'ShieldCheck', alternate_email: 'AtSign', apps: 'LayoutGrid', attach_file: 'Paperclip', badge: 'IdCard',
    block: 'Ban', cancel: 'CircleX', chat: 'MessageCircle', check_box: 'SquareCheck', check_box_outline_blank: 'Square', circle: 'Circle',
    cloud_done: 'CloudCheck', cloud_off: 'CloudOff', code: 'Code', content_copy: 'Copy', file_copy: 'Copy', contrast: 'Contrast',
    delete: 'Trash2', delete_forever: 'Trash', description: 'FileText', devices: 'MonitorSmartphone', dns: 'Server', dock_to_right: 'PanelRight',
    edit: 'Pencil', email: 'Mail', mail: 'Mail', event: 'Calendar', event_repeat: 'CalendarSync', event_available: 'CalendarCheck',
    extension: 'Puzzle', extension_off: 'PlugZap', folder: 'Folder', format_bold: 'Bold', format_italic: 'Italic', format_underlined: 'Underline',
    gpp_maybe: 'ShieldAlert', graphic_eq: 'AudioLines', grid_view: 'LayoutGrid', group: 'Users', groups: 'Users', headphones: 'Headphones',
    headset_mic: 'Headset', headset_off: 'HeadphoneOff', hearing: 'Ear', history: 'History', hourglass_top: 'Hourglass', how_to_reg: 'UserCheck',
    hub: 'Network', integrations: 'Plug', inventory_2: 'Archive', keep: 'Pin', push_pin: 'Pin', keyboard: 'Keyboard', lan: 'Network',
    library: 'Library', lightbulb: 'Lightbulb', list: 'List', login: 'LogIn', logout: 'LogOut', manage_accounts: 'UserCog',
    mark_email_read: 'MailCheck', mark_email_unread: 'Mail', memory: 'Cpu', notifications: 'Bell', notifications_paused: 'BellOff',
    notifications_active: 'BellRing', password: 'KeyRound', pending: 'Clock', person: 'User', person_add: 'UserPlus', phonelink_lock: 'Smartphone',
    privacy_tip: 'ShieldAlert', public: 'Globe', quote: 'Quote', format_quote: 'Quote', radio_button_checked: 'CircleDot', repeat: 'Repeat',
    reply: 'Reply', school: 'GraduationCap', science: 'FlaskConical', screen_share: 'ScreenShare', stop_screen_share: 'ScreenShareOff',
    sensors: 'Radio', settings: 'Settings', settings_input_antenna: 'RadioTower', settings_voice: 'Mic', shield: 'Shield',
    shield_person: 'ShieldUser', snooze: 'AlarmClockOff', star: 'Star', star_outline: 'Star', swap_horiz: 'ArrowLeftRight',
    sync_alt: 'ArrowLeftRight', sync: 'RefreshCw', table: 'Table', tag: 'Hash', task_alt: 'CircleCheckBig', touch_app: 'Pointer',
    travel_explore: 'Compass', trending_down: 'TrendingDown', tune: 'SlidersHorizontal', underline: 'Underline', verified: 'BadgeCheck',
    verified_user: 'ShieldCheck', view_agenda: 'Rows3', view_sidebar: 'PanelRight', wifi: 'Wifi', wifi_off: 'WifiOff', workspaces: 'LayoutGrid',
    military_tech: 'Crosshair', live_tv: 'Tv', menu_book: 'BookOpen', waving_hand: 'Hand', gavel: 'Gavel', calendar_month: 'Calendar',
    calendar_today: 'Calendar', schedule: 'CalendarClock', assignment: 'ClipboardList', list_alt: 'ListChecks', poll: 'Vote',
    article: 'FileText', photo_library: 'Images', image: 'Image', checklist: 'ListChecks', cast: 'Cast', stream: 'Radio',
    dark_mode: 'Moon', light_mode: 'Sun', palette: 'Palette', accessibility: 'Accessibility', language: 'Globe', refresh: 'RefreshCw',
    more_vert: 'EllipsisVertical', more_horiz: 'Ellipsis', drag_indicator: 'GripVertical', visibility: 'Eye', visibility_off: 'EyeOff',
    flag: 'Flag', my_location: 'Crosshair', map: 'Map', rocket_launch: 'Rocket', local_shipping: 'Truck', inbox: 'Inbox', bolt: 'Zap',
    emoji_events: 'Trophy', filter_list: 'Filter', sort: 'ArrowUpDown', key: 'Key', vpn_key: 'KeyRound', group_add: 'UserPlus',
    person_remove: 'UserMinus', thumb_up: 'ThumbsUp', favorite: 'Heart', bookmark: 'Bookmark', label: 'Tag', sell: 'Tag', timer: 'Timer',
    speed: 'Gauge', storage: 'HardDrive', cloud: 'Cloud', terminal: 'Terminal', bug_report: 'Bug', build: 'Wrench', vpn_lock: 'ShieldCheck',
    record: 'CircleDot', fiber_manual_record: 'CircleDot', podcasts: 'Podcast', radio: 'Radio', explore: 'Compass', home: 'House',
    forward: 'Forward', undo: 'Undo2', redo: 'Redo2', format_list_bulleted: 'List', format_list_numbered: 'ListOrdered', title: 'Heading',
    image_search: 'ImagePlus', add_photo_alternate: 'ImagePlus', smart_display: 'Youtube', hide_source: 'EyeOff', ring_volume: 'BellRing',
    monitoring: 'Activity', policy: 'ScrollText', health_and_safety: 'HeartPulse', admin_settings: 'Settings', manage_search: 'SearchCheck',
    mark_chat_unread: 'MessageSquareDot', spatial_audio: 'AudioLines', spatial_audio_off: 'AudioLines', chat_bubble: 'MessageSquare',
    forum_off: 'MessageSquareOff', person_off: 'UserX', cloud_sync: 'RefreshCw', public_off: 'Globe', priority_high: 'CircleAlert',
    phone_in_talk: 'PhoneCall', phone_missed: 'PhoneMissed', north_east: 'ArrowUpRight', south_west: 'ArrowDownLeft', hearing_disabled: 'EarOff',
  };
  const FALLBACK = { CloudCheck: 'Cloud', ShieldUser: 'Shield', CalendarSync: 'CalendarClock', IdCard: 'BadgeCheck', CircleCheckBig: 'CircleCheck' };
  const pascal = (s) => s.split(/[_-]/).map((p) => p.charAt(0).toUpperCase() + p.slice(1)).join('');
  const warned = new Set();

  function node(lucide, name) {
    const icons = lucide.icons || {};
    let key = MAP[name] || pascal(name || '');
    if (!icons[key] && FALLBACK[key]) key = FALLBACK[key];
    if (!icons[key]) { if (name && !warned.has(name)) { warned.add(name); console.warn('[mu-icon] no Lucide icon for', name); } key = 'Circle'; }
    return icons[key];
  }
  // Lucide IconNode is either [tag, attrs, children] or [[tag, attrs], …]; support both.
  function children(n) { return Array.isArray(n) && typeof n[0] === 'string' ? (n[2] || []) : n || []; }
  function build(n, size) {
    const NS = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(NS, 'svg');
    const a = { xmlns: NS, width: size, height: size, viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor', 'stroke-width': size <= 14 ? 2.25 : 2, 'stroke-linecap': 'round', 'stroke-linejoin': 'round', 'aria-hidden': 'true', focusable: 'false' };
    Object.entries(a).forEach(([k, v]) => svg.setAttribute(k, String(v)));
    svg.style.display = 'block';
    for (const [tag, attrs] of children(n)) { const el = document.createElementNS(NS, tag); Object.entries(attrs || {}).forEach(([k, v]) => el.setAttribute(k, String(v))); svg.appendChild(el); }
    return svg;
  }

  class MuIcon extends HTMLElement {
    static get observedAttributes() { return ['name', 'size']; }
    get name() { return this.getAttribute('name'); }
    set name(v) { this.setAttribute('name', v == null ? '' : String(v)); }
    get size() { return this.getAttribute('size'); }
    set size(v) { this.setAttribute('size', v == null ? '' : String(v)); }
    connectedCallback() { this.style.display = this.style.display || 'inline-flex'; this.style.flex = this.style.flex || 'none'; this.render(); }
    attributeChangedCallback() { this.render(); }
    render() {
      const size = Number(this.getAttribute('size')) || 16;
      this.style.width = this.style.height = size + 'px';
      if (!this.hasAttribute('title')) this.setAttribute('aria-hidden', 'true'); else this.setAttribute('role', 'img');
      const raw = this.getAttribute('name') || '';
      if (raw.includes('{{')) return; // unresolved template placeholder (pre-render); React sets the real name next
      const lucide = window.lucide;
      if (!lucide) { (window.__muIconQueue = window.__muIconQueue || new Set()).add(this); return; }
      const n = node(lucide, this.getAttribute('name'));
      // Shadow DOM: React (and the template parser) own the light DOM; the SVG never appears there.
      const root = this.shadowRoot || this.attachShadow({ mode: 'open' });
      root.replaceChildren(n ? build(n, size) : '');
    }
  }
  if (!customElements.get('mu-icon')) customElements.define('mu-icon', MuIcon);
  const flush = () => { const q = window.__muIconQueue; if (window.lucide && q) { q.forEach((el) => el.render()); q.clear(); } };
  const s = document.querySelector('script[data-lucide]');
  if (s && !window.lucide) s.addEventListener('load', flush); else flush();
  const t = setInterval(() => { if (window.lucide) { flush(); clearInterval(t); } }, 100);
  setTimeout(() => clearInterval(t), 15000);
})();

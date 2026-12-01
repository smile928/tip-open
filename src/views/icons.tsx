/** Stroke icons shared by 便签, 屏幕画板, 录屏, 待办, and 设置 (24×24, currentColor). The
 * drawing and recording bars use the shapes of the screenshot toolbar
 * (`src-tauri/src/editor_icons.rs`), at the same 1.75 stroke. */

type Props = { size?: number; filled?: boolean };

function Svg({ size = 18, children, filled }: Props & { children: React.ReactNode }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill={filled ? "currentColor" : "none"}
      stroke="currentColor"
      strokeWidth={1.75}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}

export const PinIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M12 16v5" />
    <path d="M8.5 3.75h7" />
    <path d="M9.75 3.75v5L6.5 12.25V16h11v-3.75l-3.25-3.5v-5" />
  </Svg>
);

export const EditIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M20.5 7.5a2.83 2.83 0 0 0-4-4L4.6 15.4a2 2 0 0 0-.5.85L3 20.1a.75.75 0 0 0 .9.9l3.85-1.1a2 2 0 0 0 .85-.5Z" />
    <path d="m14.5 5.5 4 4" />
  </Svg>
);

export const CheckIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M5 12.5 9.75 17.25 19 7.5" />
  </Svg>
);

export const CloseIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M6.5 6.5 17.5 17.5" />
    <path d="M17.5 6.5 6.5 17.5" />
  </Svg>
);

export const PlusIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M12 5.5v13" />
    <path d="M5.5 12h13" />
  </Svg>
);

export const TrashIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M4.5 7h15" />
    <path d="M9.5 7V5.5A1.5 1.5 0 0 1 11 4h2a1.5 1.5 0 0 1 1.5 1.5V7" />
    <path d="m6.5 7 .8 11.2A2 2 0 0 0 9.3 20h5.4a2 2 0 0 0 2-1.8L17.5 7" />
  </Svg>
);

export const PenIcon = EditIcon;

export const MarkerIcon = (p: Props) => (
  <Svg {...p}>
    <path d="m8 12 7.75-7.75a2.47 2.47 0 0 1 3.5 3.5L11.5 15.5" />
    <path d="m8 12 3.5 3.5-2.25 2.25h-3l-.75-.75v-2.5Z" />
    <path d="M3.5 20.75h17" />
  </Svg>
);

export const LineIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M5 19 19 5" />
  </Svg>
);

export const ArrowIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M4 20 16.75 7.25" />
    <path d="M20.75 3.25 16.65 14.15 15.55 8.45 9.85 7.35Z" fill="currentColor" strokeWidth={1.25} />
  </Svg>
);

export const RectIcon = (p: Props) => (
  <Svg {...p}>
    <rect x="3.75" y="5.25" width="16.5" height="13.5" rx="2.5" />
  </Svg>
);

export const EllipseIcon = (p: Props) => (
  <Svg {...p}>
    <ellipse cx="12" cy="12" rx="9" ry="7.5" />
  </Svg>
);

export const EraserIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M8.5 20 4.2 15.7a2 2 0 0 1 0-2.8L12.9 4.2a2 2 0 0 1 2.8 0l4.1 4.1a2 2 0 0 1 0 2.8L10.9 20" />
    <path d="M8.5 20h11" />
    <path d="m8.5 8.75 6.75 6.75" />
  </Svg>
);

export const MouseIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M5 4.5 19 10.2l-6.1 2.2-2.2 6.1Z" />
  </Svg>
);

export const UndoIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M8.5 14 3.75 9.25 8.5 4.5" />
    <path d="M3.75 9.25h11a5.5 5.5 0 0 1 0 11H11" />
  </Svg>
);

export const RedoIcon = (p: Props) => (
  <Svg {...p}>
    <path d="m15.5 14 4.75-4.75L15.5 4.5" />
    <path d="M20.25 9.25h-11a5.5 5.5 0 0 0 0 11H13" />
  </Svg>
);

export const PauseIcon = (p: Props) => (
  <Svg {...p}>
    <rect x="6.5" y="5" width="3.5" height="14" rx="1.25" fill="currentColor" />
    <rect x="14" y="5" width="3.5" height="14" rx="1.25" fill="currentColor" />
  </Svg>
);

export const PlayIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M7.5 5.6v12.8a1 1 0 0 0 1.5.86l10.2-6.4a1 1 0 0 0 0-1.72L9 4.74a1 1 0 0 0-1.5.86Z" fill="currentColor" />
  </Svg>
);

export const StopIcon = (p: Props) => (
  <Svg {...p} filled>
    <rect x="6" y="6" width="12" height="12" rx="2" />
  </Svg>
);

export const SpeakerIcon = ({ off, ...p }: Props & { off?: boolean }) => (
  <Svg {...p}>
    <path d="M11 5 6 9H3v6h3l5 4Z" />
    {off ? (
      <>
        <line x1="22" y1="9" x2="16" y2="15" />
        <line x1="16" y1="9" x2="22" y2="15" />
      </>
    ) : (
      <>
        <path d="M15.5 8.5a5 5 0 0 1 0 7" />
        <path d="M19 5a10 10 0 0 1 0 14" />
      </>
    )}
  </Svg>
);

export const MicIcon = ({ off, ...p }: Props & { off?: boolean }) => (
  <Svg {...p}>
    <rect x="9" y="2" width="6" height="12" rx="3" />
    <path d="M19 10v1a7 7 0 0 1-14 0v-1" />
    <line x1="12" y1="18" x2="12" y2="22" />
    {off && <line x1="3" y1="3" x2="21" y2="21" />}
  </Svg>
);

export const GripIcon = (p: Props) => (
  <Svg {...p}>
    <circle cx="9" cy="6" r="1" />
    <circle cx="15" cy="6" r="1" />
    <circle cx="9" cy="12" r="1" />
    <circle cx="15" cy="12" r="1" />
    <circle cx="9" cy="18" r="1" />
    <circle cx="15" cy="18" r="1" />
  </Svg>
);

export const SlidersIcon = (p: Props) => (
  <Svg {...p}>
    <line x1="4" y1="6" x2="20" y2="6" />
    <line x1="4" y1="12" x2="20" y2="12" />
    <line x1="4" y1="18" x2="20" y2="18" />
    <circle cx="9" cy="6" r="2" />
    <circle cx="15" cy="12" r="2" />
    <circle cx="8" cy="18" r="2" />
  </Svg>
);

export const LanguageIcon = (p: Props) => (
  <Svg {...p}>
    <path d="m5 8 6 6" />
    <path d="m4 14 6-6 2-3" />
    <path d="M2 5h12" />
    <path d="M7 2h1" />
    <path d="m22 22-5-10-5 10" />
    <path d="M14 18h6" />
  </Svg>
);

export const ScanIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M3 7V5a2 2 0 0 1 2-2h2" />
    <path d="M17 3h2a2 2 0 0 1 2 2v2" />
    <path d="M21 17v2a2 2 0 0 1-2 2h-2" />
    <path d="M7 21H5a2 2 0 0 1-2-2v-2" />
    <line x1="7" y1="12" x2="17" y2="12" />
  </Svg>
);

export const VideoIcon = (p: Props) => (
  <Svg {...p}>
    <rect x="2" y="6" width="14" height="12" rx="2" />
    <path d="m22 8-6 4 6 4Z" />
  </Svg>
);

export const KeyboardIcon = (p: Props) => (
  <Svg {...p}>
    <rect x="2" y="5" width="20" height="14" rx="2" />
    <path d="M6 9h.01M10 9h.01M14 9h.01M18 9h.01M6 13h.01M18 13h.01" />
    <path d="M10 13h4" />
    <path d="M8 16h8" />
  </Svg>
);

export const UserIcon = (p: Props) => (
  <Svg {...p}>
    <circle cx="12" cy="8" r="4" />
    <path d="M4 21a8 8 0 0 1 16 0" />
  </Svg>
);

export const InfoIcon = (p: Props) => (
  <Svg {...p}>
    <circle cx="12" cy="12" r="10" />
    <line x1="12" y1="16" x2="12" y2="12" />
    <line x1="12" y1="8" x2="12.01" y2="8" />
  </Svg>
);

export const ChevronIcon = (p: Props) => (
  <Svg {...p}>
    <polyline points="9 18 15 12 9 6" />
  </Svg>
);

export const BackIcon = (p: Props) => (
  <Svg {...p}>
    <polyline points="15 18 9 12 15 6" />
  </Svg>
);

export const GearIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
    <circle cx="12" cy="12" r="3" />
  </Svg>
);

export const HourglassIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M5 22h14M5 2h14" />
    <path d="M17 22v-4.17a2 2 0 0 0-.59-1.42L12 12l-4.41 4.41A2 2 0 0 0 7 17.83V22" />
    <path d="M7 2v4.17a2 2 0 0 0 .59 1.42L12 12l4.41-4.41A2 2 0 0 0 17 6.17V2" />
  </Svg>
);

export const RepeatIcon = (p: Props) => (
  <Svg {...p}>
    <path d="m17 2 4 4-4 4" />
    <path d="M3 11v-1a4 4 0 0 1 4-4h14" />
    <path d="m7 22-4-4 4-4" />
    <path d="M21 13v1a4 4 0 0 1-4 4H3" />
  </Svg>
);

export const CalendarIcon = (p: Props) => (
  <Svg {...p}>
    <rect x="3" y="4" width="18" height="18" rx="2" />
    <path d="M16 2v4M8 2v4M3 10h18" />
  </Svg>
);

export const ReportIcon = (p: Props) => (
  <Svg {...p}>
    <path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z" />
    <path d="M14 2v4a2 2 0 0 0 2 2h4" />
    <path d="M8 13h8M8 17h5" />
  </Svg>
);

export const CopyIcon = (p: Props) => (
  <Svg {...p}>
    <rect x="8" y="8" width="14" height="14" rx="2" />
    <path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2" />
  </Svg>
);

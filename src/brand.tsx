// Tip's app icon for every page. It is the bundle icon `tauri icon` writes from
// `src-tauri/icons/icon-source.png`, imported from there, so a new icon needs
// no copy here. The core reads the same files (`src-tauri/src/brand.rs`).
import appIcon from "../src-tauri/icons/128x128@2x.png";
import pelican from "../src-tauri/icons/pelican-fat.svg";

export const APP_ICON = appIcon;

export function AppIcon({ size, className }: { size: number; className?: string }) {
  return <img className={className} src={APP_ICON} width={size} height={size} alt="" draggable={false} />;
}

/** The chubby one-colour pelican with no tile behind it, as in the app icon. It takes the text colour, so it is white on the dark theme and black on the light one. */
export function PelicanMark({ size, className }: { size: number; className?: string }) {
  const mask = `url("${pelican}")`;
  return (
    <span
      className={className}
      aria-hidden="true"
      style={{
        display: "block",
        width: size,
        height: size,
        backgroundColor: "var(--ink)",
        WebkitMaskImage: mask,
        maskImage: mask,
        WebkitMaskSize: "contain",
        maskSize: "contain",
        WebkitMaskRepeat: "no-repeat",
        maskRepeat: "no-repeat",
        WebkitMaskPosition: "center",
        maskPosition: "center",
      }}
    />
  );
}

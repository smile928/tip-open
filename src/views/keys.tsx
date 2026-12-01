/** Mouse buttons in a chord, drawn as the word people say. */
const BUTTON_CAPS: Record<string, string> = {
  Click: "左键",
  RightClick: "右键",
  MiddleClick: "中键",
};

/** A shortcut drawn as keycaps, one per key: `Ctrl+Alt+D` becomes Ctrl, Alt, D. */
export function Keys({ combo }: { combo: string }) {
  const parts = combo
    .split("+")
    .map((part) => part.trim())
    .filter(Boolean)
    .map((part) => BUTTON_CAPS[part] ?? part);
  if (parts.length === 0) return null;
  return (
    <span className="keys">
      {parts.map((part, index) => (
        <kbd key={`${index}-${part}`}>{part}</kbd>
      ))}
    </span>
  );
}

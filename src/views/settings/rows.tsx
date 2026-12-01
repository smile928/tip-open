import type { ReactNode } from "react";
import type { AppConfig } from "../../defaults";

/** Applies a change to the live config. Every call schedules an autosave. */
export type Edit = (change: Partial<AppConfig> | ((current: AppConfig) => AppConfig)) => void;

export type PanelProps = { config: AppConfig; edit: Edit };

export type Option = { value: string | number; label: string };

/** A titled block of rows on one rounded card. */
export function Group({
  title,
  action,
  foot,
  children,
}: {
  title?: string;
  action?: ReactNode;
  foot?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="set-group">
      {(title || action) && (
        <div className="set-group-head">
          {title && <h2>{title}</h2>}
          {action}
        </div>
      )}
      <div className="set-card">{children}</div>
      {foot && <p className="set-foot">{foot}</p>}
    </section>
  );
}

/** Label and caption on the left, the control on the right. */
export function Row({
  label,
  hint,
  htmlFor,
  children,
}: {
  label: ReactNode;
  hint?: ReactNode;
  htmlFor?: string;
  children: ReactNode;
}) {
  return (
    <div className="set-row">
      <div className="set-row-text">
        {htmlFor ? (
          <label className="set-label" htmlFor={htmlFor}>
            {label}
          </label>
        ) : (
          <span className="set-label">{label}</span>
        )}
        {hint && <p className="set-hint">{hint}</p>}
      </div>
      <div className="set-row-control">{children}</div>
    </div>
  );
}

export function Toggle({
  id,
  checked,
  onChange,
}: {
  id: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <input
      id={id}
      className="set-toggle"
      type="checkbox"
      role="switch"
      checked={checked}
      onChange={(event) => onChange(event.target.checked)}
    />
  );
}

export function Select({
  id,
  value,
  options,
  onChange,
}: {
  id: string;
  value: string | number;
  options: ReadonlyArray<Option>;
  onChange: (value: string) => void;
}) {
  return (
    <select id={id} className="set-select" value={value} onChange={(event) => onChange(event.target.value)}>
      {options.map((option) => (
        <option key={option.value} value={option.value}>
          {option.label}
        </option>
      ))}
    </select>
  );
}

/** A labelled text input inside an expanded engine row. */
export function Field({
  id,
  label,
  hint,
  children,
}: {
  id: string;
  label: string;
  hint?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="set-field">
      <label className="set-label" htmlFor={id}>
        {label}
      </label>
      <div>
        {children}
        {hint && <p className="set-hint">{hint}</p>}
      </div>
    </div>
  );
}

import { useEffect, useRef, useState } from "react";
import { errorMessage } from "../../lib/backend";
import { dropDraft, setDraft, useDraft } from "../../store/drafts";

/** Text that saves when you leave the field. Escape puts the saved text back. */
export function NotesField({
  field,
  label,
  placeholder,
  value,
  onSave,
}: {
  field: string;
  label: string;
  placeholder: string;
  value: string;
  onSave: (text: string) => Promise<boolean>;
}) {
  const draft = useDraft(field);
  const save = async () => {
    if (draft === undefined) return;
    if (draft.trim() === value || (await onSave(draft))) dropDraft(field);
  };
  return (
    <textarea
      rows={1}
      className="block-notes"
      aria-label={label}
      placeholder={placeholder}
      value={draft ?? value}
      onChange={(event) => setDraft(field, event.target.value)}
      onBlur={() => void save()}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.stopPropagation();
        dropDraft(field);
      }}
    />
  );
}

/** A name you can type over. A refused one stays in the field with the reason. */
export function NameField({
  label,
  name,
  naming,
  onNaming,
  onRename,
}: {
  label: string;
  name: string;
  /** It was just made, so its name is ready to be typed over. */
  naming: boolean;
  onNaming: () => void;
  /** Resolves the name as saved, or rejects with what is wrong with it. */
  onRename: (name: string) => Promise<string>;
}) {
  const input = useRef<HTMLInputElement | null>(null);
  const [value, setValue] = useState(name);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!naming) return;
    input.current?.focus();
    input.current?.select();
    onNaming();
  }, [naming, onNaming]);

  const save = async () => {
    if (value.trim() === name) {
      setValue(name);
      setError(null);
      return;
    }
    try {
      setValue(await onRename(value));
      setError(null);
    } catch (err) {
      setError(errorMessage(err));
    }
  };
  return (
    <div className="block-name">
      <input
        ref={input}
        aria-label={label}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? "block-name-error" : undefined}
        value={value}
        onChange={(event) => {
          setValue(event.target.value);
          setError(null);
        }}
        onBlur={() => void save()}
        onKeyDown={(event) => {
          if (event.key === "Enter") event.currentTarget.blur();
          if (event.key === "Escape") {
            event.stopPropagation();
            setValue(name);
            setError(null);
          }
        }}
      />
      {error && (
        <p id="block-name-error" className="error-text small" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

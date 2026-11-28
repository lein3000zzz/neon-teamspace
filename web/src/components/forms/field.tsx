import { cn } from "cn";
import { CircleAlert } from "lucide-react";
import { useId, type ReactNode } from "react";
import { Checkbox } from "@/components/ui/checkbox";
import { Label } from "@/components/ui/label";

/** What a field hands its control, so the label, hint and error are tied to it. */
export type FieldControl = {
  id: string;
  "aria-describedby"?: string;
  "aria-invalid"?: true;
};

type FieldProps = {
  label: ReactNode;
  hint?: ReactNode;
  /** Shown under the control, which is then marked invalid unless `invalid` says not. */
  error?: string | undefined;
  /**
   * Whether the control is marked invalid: by default when there is an error. False for
   * an error that is not about what the control holds, such as a refusal to send too
   * often, which still shows and is read out, but does not call the value wrong.
   */
  invalid?: boolean | undefined;
  /**
   * Reads the error out as it appears: for one that comes back from the
   * server after a press, which no move of the focus tells of.
   */
  announce?: boolean;
  /** Beside the label, such as a "Forgot your password?" link. */
  aside?: ReactNode;
  className?: string;
  /**
   * Gets the props for the control, and the label's id, for a control that is
   * a group and is named by aria-labelledby rather than by a <label for>.
   */
  children: (control: FieldControl, labelId: string) => ReactNode;
};

/**
 * A label, its control, then the error and the hint. The control is described
 * by both, so a screen reader reads why it is invalid as it lands on it.
 */
export function Field({
  label,
  hint,
  error,
  invalid,
  announce,
  aside,
  className,
  children,
}: FieldProps) {
  const id = useId();
  const errorId = `${id}-error`;
  const hintId = `${id}-hint`;
  // A hint that says what the error says already, such as a password's
  // minimum, is said once.
  const showHint = hint !== undefined && hint !== error;
  const describedBy = [error ? errorId : undefined, showHint ? hintId : undefined]
    .filter((part) => part !== undefined)
    .join(" ");
  return (
    <div className={cn("grid content-start gap-1.5", className)}>
      <div className="flex flex-wrap items-baseline justify-between gap-x-3">
        <Label id={`${id}-label`} htmlFor={id}>
          {label}
        </Label>
        {aside}
      </div>
      {children(
        {
          id,
          ...(describedBy === "" ? {} : { "aria-describedby": describedBy }),
          ...((invalid ?? Boolean(error)) ? { "aria-invalid": true as const } : {}),
        },
        `${id}-label`,
      )}
      {error && (
        <p
          id={errorId}
          role={announce === true ? "alert" : undefined}
          className="flex items-start gap-1.5 text-sm text-bad"
        >
          <CircleAlert aria-hidden className="mt-0.5 size-4 shrink-0" />
          {error}
        </p>
      )}
      {showHint && (
        <p id={hintId} className="text-xs text-muted-foreground">
          {hint}
        </p>
      )}
    </div>
  );
}

type CheckboxFieldProps = {
  label: ReactNode;
  hint?: ReactNode;
  checked: boolean;
  disabled?: boolean;
  onCheckedChange: (checked: boolean) => void;
};

/** A checkbox whose whole row, label included, takes the press. */
export function CheckboxField({
  label,
  hint,
  checked,
  disabled,
  onCheckedChange,
}: CheckboxFieldProps) {
  const id = useId();
  return (
    <div className="flex min-h-(--tap) items-start gap-3">
      <Checkbox
        id={id}
        checked={checked}
        disabled={disabled ?? false}
        onCheckedChange={(state) => onCheckedChange(state === true)}
        className="mt-[calc((var(--tap)-1.25rem)/2)]"
        {...(hint === undefined ? {} : { "aria-describedby": `${id}-hint` })}
      />
      <div className="grid min-h-(--tap) content-center gap-0.5">
        <Label htmlFor={id} className="cursor-pointer">
          {label}
        </Label>
        {hint !== undefined && (
          <p id={`${id}-hint`} className="text-xs text-muted-foreground">
            {hint}
          </p>
        )}
      </div>
    </div>
  );
}

type RadioFieldProps = {
  /** The group's name, which every radio of the group shares. */
  name: string;
  label: ReactNode;
  hint: ReactNode;
  checked: boolean;
  disabled?: boolean;
  onChoose: () => void;
};

/**
 * One choice among several, a radio with its label and hint, a full control
 * height. The radios of a group sit in a fieldset whose legend names them.
 */
export function RadioField({ name, label, hint, checked, disabled, onChoose }: RadioFieldProps) {
  const id = useId();
  return (
    <div className="flex min-h-(--tap) items-start gap-3">
      <input
        id={id}
        type="radio"
        name={name}
        checked={checked}
        disabled={disabled ?? false}
        onChange={onChoose}
        aria-describedby={`${id}-hint`}
        className="mt-[calc((var(--tap)-1rem)/2)] size-4 shrink-0 accent-primary"
      />
      <div className="grid min-h-(--tap) content-center gap-0.5">
        <label htmlFor={id} className="cursor-pointer text-sm font-medium">
          {label}
        </label>
        <p id={`${id}-hint`} className="text-xs text-muted-foreground">
          {hint}
        </p>
      </div>
    </div>
  );
}

/** Moves focus to the first field a submit found wrong, by its name in the form. */
export function focusFirstInvalid(form: HTMLFormElement, names: readonly string[]) {
  for (const name of names) {
    const element = form.elements.namedItem(name);
    if (element instanceof HTMLElement) {
      element.focus();
      return;
    }
  }
}

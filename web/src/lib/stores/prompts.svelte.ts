export type TextPrompt = {
  kind: 'text';
  title: string;
  label: string;
  value: string;
  okLabel: string;
  resolve: (value: string | null) => void;
};

export type ConfirmPrompt = {
  kind: 'confirm';
  title: string;
  message: string;
  okLabel: string;
  danger: boolean;
  resolve: (value: boolean) => void;
};

export type PromptRequest = TextPrompt | ConfirmPrompt;

/** Promise-based text and confirm dialogs, shown by PromptHost. */
class PromptStore {
  current = $state<PromptRequest | null>(null);

  text(opts: { title: string; label: string; value?: string; okLabel?: string }): Promise<string | null> {
    this.cancel();
    const { promise, resolve } = Promise.withResolvers<string | null>();
    this.current = {
      kind: 'text',
      title: opts.title,
      label: opts.label,
      value: opts.value ?? '',
      okLabel: opts.okLabel ?? 'OK',
      resolve,
    };
    return promise;
  }

  confirm(opts: { title: string; message: string; okLabel?: string; danger?: boolean }): Promise<boolean> {
    this.cancel();
    const { promise, resolve } = Promise.withResolvers<boolean>();
    this.current = {
      kind: 'confirm',
      title: opts.title,
      message: opts.message,
      okLabel: opts.okLabel ?? 'OK',
      danger: opts.danger ?? false,
      resolve,
    };
    return promise;
  }

  answerText(value: string): void {
    const req = this.current;
    if (req?.kind !== 'text') return;
    this.current = null;
    req.resolve(value);
  }

  answerConfirm(value: boolean): void {
    const req = this.current;
    if (req?.kind !== 'confirm') return;
    this.current = null;
    req.resolve(value);
  }

  /** Dismisses the open prompt as a cancel (Escape or backdrop). */
  cancel(): void {
    const req = this.current;
    if (!req) return;
    this.current = null;
    if (req.kind === 'text') req.resolve(null);
    else req.resolve(false);
  }
}

export const prompts = new PromptStore();

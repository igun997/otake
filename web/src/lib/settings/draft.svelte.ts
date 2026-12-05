import type { Settings } from '../api';

/**
 * Editable copy of Settings for the forms. The write-only fields (uteke token, LLM API key) are kept
 * apart: they are sent only when the user typed something (an empty string clears the stored value).
 */
export class SettingsDraft {
  value: Settings;
  tokenInput = $state<string | null>(null);
  apiKeyInput = $state<string | null>(null);

  constructor(source: Settings) {
    this.value = $state(structuredClone($state.snapshot(source)) as Settings);
  }

  /** The body for PUT /api/settings. */
  toPayload(): Settings {
    const payload = $state.snapshot(this.value) as Settings;
    if (this.tokenInput === null) {
      delete payload.adapter.uteke.token;
    } else {
      payload.adapter.uteke.token = this.tokenInput;
    }
    if (this.apiKeyInput === null) {
      delete payload.llm.api_key;
    } else {
      payload.llm.api_key = this.apiKeyInput;
    }
    return payload;
  }
}

import type { Settings } from '../api';

/**
 * Editable copy of Settings for the forms. The write-only fields (uteke token, LLM and speech to text
 * API keys) are kept apart: they are sent only when the user typed something (an empty string clears
 * the stored value).
 */
export class SettingsDraft {
  value: Settings;
  tokenInput = $state<string | null>(null);
  apiKeyInput = $state<string | null>(null);
  sttApiKeyInput = $state<string | null>(null);
  readonly #llmBaseUrl: string;
  readonly #sttBaseUrl: string;

  constructor(source: Settings) {
    this.value = $state(structuredClone($state.snapshot(source)) as Settings);
    this.#llmBaseUrl = source.llm.base_url;
    this.#sttBaseUrl = source.stt.remote.base_url;
  }

  /** True when saving drops the saved chat key: the endpoint changed and no new key is typed. */
  get llmKeyWillClear(): boolean {
    return this.value.llm.api_key_set && this.apiKeyInput === null && this.value.llm.base_url !== this.#llmBaseUrl;
  }

  /** True when saving drops the saved speech to text key: the endpoint changed and no new key is typed. */
  get sttKeyWillClear(): boolean {
    return (
      this.value.stt.remote.api_key_set && this.sttApiKeyInput === null && this.value.stt.remote.base_url !== this.#sttBaseUrl
    );
  }

  /** The body for PUT /api/w/{id}/settings. */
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
    if (this.sttApiKeyInput === null) {
      delete payload.stt.remote.api_key;
    } else {
      payload.stt.remote.api_key = this.sttApiKeyInput;
    }
    return payload;
  }
}

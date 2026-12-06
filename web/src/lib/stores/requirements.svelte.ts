import { api, type Requirement, type RequirementId } from '../api';
import { errorMessage } from '../util';

/** What this instance needs installed. Kept fresh by the app-level `requirements` event. */
class RequirementStore {
  list = $state.raw<Requirement[]>([]);
  loaded = $state(false);
  error = $state('');

  get(id: RequirementId): Requirement | undefined {
    return this.list.find((r) => r.id === id);
  }

  async load(): Promise<void> {
    try {
      this.list = await api.requirements();
      this.error = '';
    } catch (err) {
      this.error = errorMessage(err);
    } finally {
      this.loaded = true;
    }
  }

  /** Starts an install. Progress arrives through the `requirements` event; the list is reloaded here too. */
  async install(id: RequirementId, model?: string): Promise<void> {
    await api.installRequirement(id, model);
    await this.load();
  }
}

export const requirements = new RequirementStore();

<script lang="ts">
  import { onMount } from 'svelte';
  import { Trash2 } from '@lucide/svelte';
  import { ApiError, team, type Invite, type Member, type MemberRole, type MembersPage } from '../api';
  import { prompts } from '../stores/prompts.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage, formatTime } from '../util';
  import CopyBlock from './CopyBlock.svelte';

  const ROLE_LABELS: Record<MemberRole, string> = { editor: 'Editor', viewer: 'Viewer' };
  const ROLE_HELP: Record<MemberRole, string> = {
    editor: 'Editor: can read and change',
    viewer: 'Viewer: can read',
  };

  let page = $state<MembersPage | null>(null);
  let loadError = $state('');
  // The last link made (an invitation or a password reset) with what happened to its mail.
  let shown = $state<{ title: string; link: string; note: string } | null>(null);
  let email = $state('');
  let role = $state<MemberRole>('viewer');
  let inviting = $state(false);
  let inviteError = $state('');

  onMount(() => {
    void load();
  });

  async function load(): Promise<void> {
    try {
      page = await team.members();
      loadError = '';
    } catch (err) {
      loadError = errorMessage(err);
    }
  }

  /** What the admin is told about the mail of an invitation or a reset link. */
  function inviteNote(address: string, mailed: boolean, mailError: string | null): string {
    if (mailed) return `The invitation was mailed to ${address}. The link works too.`;
    if (mailError) return `The mail was not sent: ${mailError}. Pass this link on yourself.`;
    return 'Mail is not set up, so pass this link on yourself.';
  }

  async function invite(): Promise<void> {
    const address = email.trim();
    if (!address || inviting) return;
    inviting = true;
    inviteError = '';
    try {
      const result = await team.invite(address, role);
      email = '';
      shown = {
        title: `Invitation for ${address}`,
        link: result.link,
        note: inviteNote(address, result.mailed, result.mail_error),
      };
      await load();
    } catch (err) {
      inviteError =
        err instanceof ApiError && err.status === 409 ? `${address} is already a member of this workspace.` : errorMessage(err);
    } finally {
      inviting = false;
    }
  }

  async function resend(item: Invite): Promise<void> {
    try {
      const result = await team.resendInvite(item.id);
      shown = {
        title: `Invitation for ${item.email}`,
        link: result.link,
        note: inviteNote(item.email, result.mailed, result.mail_error),
      };
      await load();
    } catch (err) {
      toasts.error(err);
    }
  }

  async function cancelInvite(item: Invite): Promise<void> {
    const ok = await prompts.confirm({
      title: 'Cancel invitation?',
      message: `The link for ${item.email} stops working at once.`,
      okLabel: 'Cancel invitation',
      danger: true,
    });
    if (!ok) return;
    try {
      await team.cancelInvite(item.id);
      await load();
    } catch (err) {
      toasts.error(err);
    }
  }

  async function changeRole(member: Member, next: MemberRole): Promise<void> {
    try {
      await team.setMemberRole(member.id, next);
      await load();
    } catch (err) {
      toasts.error(err);
      await load();
    }
  }

  async function remove(member: Member): Promise<void> {
    const ok = await prompts.confirm({
      title: `Remove ${member.name}?`,
      message: `${member.email} loses access to this workspace. Someone left in no workspace loses their account, with its tokens.`,
      okLabel: 'Remove',
      danger: true,
    });
    if (!ok) return;
    try {
      await team.removeMember(member.id);
      await load();
    } catch (err) {
      toasts.error(err);
    }
  }

  async function resetPassword(member: Member): Promise<void> {
    try {
      const result = await team.resetMemberPassword(member.id);
      shown = {
        title: `Password reset for ${member.email}`,
        link: result.link,
        note: result.mailed
          ? `The link was mailed to ${member.email}. It works once, for 1 hour.`
          : 'Pass this link on yourself. It works once, for 1 hour.',
      };
    } catch (err) {
      toasts.error(err);
    }
  }
</script>

<div class="stack">
  {#if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {/if}

  {#if page}
    {#if !page.mail}
      <p class="field-hint">Without mail, invitations give you a link to pass on yourself.</p>
    {/if}

    <div class="block">
      <h4 class="block-title" id="members-heading">Members</h4>
      <ul class="rows" aria-labelledby="members-heading">
        {#each page.members as member (member.id)}
          <li class="member">
            <span class="who">
              <span class="name">{member.name}</span>
              <span class="meta">{member.email} · {member.last_seen ? `last seen ${formatTime(member.last_seen)}` : 'never signed in'}</span>
            </span>
            <select
              class="select role"
              aria-label="Role of {member.name}"
              value={member.role}
              onchange={(e) => void changeRole(member, e.currentTarget.value as MemberRole)}
            >
              <option value="editor">Editor</option>
              <option value="viewer">Viewer</option>
            </select>
            <button type="button" class="btn btn-sm btn-ghost" onclick={() => void resetPassword(member)}>
              Reset password
            </button>
            <button
              type="button"
              class="icon-btn"
              aria-label="Remove {member.name}"
              title="Remove from this workspace"
              onclick={() => void remove(member)}
            >
              <Trash2 size={15} aria-hidden="true" />
            </button>
          </li>
        {:else}
          <li class="muted">No members yet.</li>
        {/each}
      </ul>
    </div>

    <div class="block">
      <h4 class="block-title" id="invites-heading">Pending invitations</h4>
      <ul class="rows" aria-labelledby="invites-heading">
        {#each page.invites as item (item.id)}
          <li class="member">
            <span class="who">
              <span class="name">{item.email}</span>
              <span class="meta">
                {ROLE_LABELS[item.role]} · sent {formatTime(item.created)} · expires {formatTime(item.expires)}
              </span>
            </span>
            <button type="button" class="btn btn-sm btn-ghost" onclick={() => void resend(item)}>Send again</button>
            <button type="button" class="btn btn-sm btn-ghost" onclick={() => void cancelInvite(item)}>Cancel</button>
          </li>
        {:else}
          <li class="muted">No invitations waiting.</li>
        {/each}
      </ul>
    </div>

    <div class="block">
      <h4 class="block-title" id="invite-heading">Invite by email</h4>
      <div class="invite">
        <label class="field grow">
          <span>Email</span>
          <input class="input" type="email" bind:value={email} autocomplete="off" spellcheck="false" autocapitalize="off" />
        </label>
        <label class="field">
          <span>Role</span>
          <select class="select" bind:value={role}>
            <option value="editor">{ROLE_HELP.editor}</option>
            <option value="viewer">{ROLE_HELP.viewer}</option>
          </select>
        </label>
        <button
          type="button"
          class="btn btn-primary"
          onclick={invite}
          disabled={inviting || email.trim() === ''}
          aria-busy={inviting}
        >
          {#if inviting}<span class="spinner"></span>{/if} Invite
        </button>
      </div>
      {#if inviteError}
        <p class="notice notice-error" role="alert">{inviteError}</p>
      {/if}
    </div>

    {#if shown}
      <div class="stack" role="status">
        <CopyBlock label={shown.title} text={shown.link} />
        <p class="field-hint">{shown.note}</p>
      </div>
    {/if}
  {:else if !loadError}
    <p class="field-hint"><span class="spinner"></span> Loading members…</p>
  {/if}
</div>

<style>
  .block {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }

  .block-title {
    margin: 0;
    font-size: 14px;
    font-weight: 500;
    color: var(--text-muted);
  }

  .member {
    flex-wrap: wrap;
  }

  .who {
    display: flex;
    flex: 1 1 200px;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .name {
    font-size: 14px;
    font-weight: 500;
  }

  .meta {
    font-size: 12px;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .role {
    width: auto;
    min-width: 96px;
  }

  .invite {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 12px;
  }

  .grow {
    flex: 1 1 200px;
  }
</style>

import type { Profile } from '../../app/app';

export const PROFILE_COLORS = ['#45c4b0', '#61afef', '#7eca93', '#e5c07b', '#d19a66', '#e06c75', '#c678dd', '#a78bfa'];

export function ProfileBadge({ profile }: { profile: Profile }) {
  return <span className="profile-badge" style={{ background: profile.color || PROFILE_COLORS[0] }} aria-hidden="true">{(profile.name.trim()[0] ?? '?').toUpperCase()}</span>;
}

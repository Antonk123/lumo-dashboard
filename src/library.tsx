import {
  siPlex,
  siHomeassistant,
  siUbiquiti,
  siPortainer,
  siDocker,
  siRadarr,
  siSonarr,
  siProxmox,
  siJellyfin,
  siPihole,
  siUptimekuma,
  siImmich,
  siQbittorrent,
  siNginxproxymanager,
  siNginx,
  siAudiobookshelf,
  siNextcloud,
  siGrafana,
  siBitwarden,
  siAdguard,
  siTailscale,
  siHomepage,
  siHomarr,
  siNodered,
  siEsphome,
  siFrigate,
  siSynology,
  siTruenas,
  siUnraid,
  siSyncthing,
  siAuthentik,
  siPaperlessngx,
  siZigbee2mqtt,
  siWireguard,
  siInfluxdb,
  siVaultwarden,
  type SimpleIcon,
} from 'simple-icons';
const brands: SimpleIcon[] = [
  siPlex,
  siHomeassistant,
  siUbiquiti,
  siPortainer,
  siDocker,
  siRadarr,
  siSonarr,
  siProxmox,
  siJellyfin,
  siPihole,
  siUptimekuma,
  siImmich,
  siQbittorrent,
  siNginxproxymanager,
  siNginx,
  siAudiobookshelf,
  siNextcloud,
  siGrafana,
  siBitwarden,
  siAdguard,
  siTailscale,
  siHomepage,
  siHomarr,
  siNodered,
  siEsphome,
  siFrigate,
  siSynology,
  siTruenas,
  siUnraid,
  siSyncthing,
  siAuthentik,
  siPaperlessngx,
  siZigbee2mqtt,
  siWireguard,
  siInfluxdb,
  siVaultwarden,
];
const normal = (s: string) => s.toLowerCase().replace(/[^a-z0-9]/g, '');
const id = (b: SimpleIcon) => 'brand-' + normal(b.slug);
const alias: Record<string, string> = {
  unifi: 'ubiquiti',
  unifinetwork: 'ubiquiti',
  npm: 'nginxproxymanager',
  ha: 'homeassistant',
  pbs: 'proxmox',
  pve: 'proxmox',
  uptime: 'uptimekuma',
  qbit: 'qbittorrent',
  plexmediaserver: 'plex',
  photos: 'immich',
};
export const brandIds = brands.map(id);
export const brandName = (key: string) => brands.find((x) => id(x) === key)?.title;
export function identify(value: string) {
  const name = normal(value);
  if (!name) return '';
  const match = Object.hasOwn(alias, name) ? alias[name] : name;
  const b =
    brands.find((b) => normal(b.title) === match || normal(b.slug) === match) ??
    brands.find((b) => match.startsWith(normal(b.slug)));
  return b ? id(b) : '';
}
export function Brand({ icon }: { icon: string }) {
  const b = brands.find((x) => id(x) === icon);
  if (!b) return null;
  const rgb = b.hex.match(/../g)!.map((n) => Number.parseInt(n, 16));
  const dark = rgb[0] * 299 + rgb[1] * 587 + rgb[2] * 114 > 151000;
  return (
    <span
      data-brand={normal(b.slug)}
      className="symbol branded"
      style={{ backgroundColor: '#' + b.hex, color: dark ? '#122039' : 'white' }}
    >
      <svg aria-hidden="true" viewBox="0 0 24 24">
        <path fill="currentColor" d={b.path} />
      </svg>
    </span>
  );
}

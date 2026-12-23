import {
  Building2,
  CableCar,
  Clock,
  CloudRain,
  CloudSun,
  Compass,
  Flame,
  Globe,
  Hand,
  Landmark,
  LocateFixed,
  Navigation,
  Orbit,
  Plane,
  Ruler,
  Search,
  Sparkles,
  Sun,
  Video,
  type LucideIcon,
} from "lucide-react";

const ICONS: Record<string, LucideIcon> = {
  "building-2": Building2,
  "cable-car": CableCar,
  clock: Clock,
  "cloud-rain": CloudRain,
  "cloud-sun": CloudSun,
  compass: Compass,
  flame: Flame,
  globe: Globe,
  hand: Hand,
  landmark: Landmark,
  "locate-fixed": LocateFixed,
  navigation: Navigation,
  orbit: Orbit,
  plane: Plane,
  ruler: Ruler,
  search: Search,
  sparkles: Sparkles,
  sun: Sun,
  video: Video,
};

export function ShowcaseIcon({
  name,
  className = "size-4",
}: {
  name: string;
  className?: string;
}) {
  const Icon = ICONS[name] ?? Compass;
  return <Icon className={className} strokeWidth={1.75} aria-hidden="true" />;
}

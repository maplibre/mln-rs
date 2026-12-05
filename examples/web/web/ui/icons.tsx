import {
  Activity,
  Bike,
  Building2,
  Clock,
  Compass,
  Globe,
  Hand,
  Landmark,
  LocateFixed,
  Map as MapIcon,
  Navigation,
  Ruler,
  Search,
  Ship,
  Sparkles,
  TrainFront,
  TramFront,
  type LucideIcon,
} from "lucide-react";

const ICONS: Record<string, LucideIcon> = {
  activity: Activity,
  bike: Bike,
  "building-2": Building2,
  clock: Clock,
  compass: Compass,
  globe: Globe,
  hand: Hand,
  landmark: Landmark,
  "locate-fixed": LocateFixed,
  map: MapIcon,
  navigation: Navigation,
  ruler: Ruler,
  search: Search,
  ship: Ship,
  sparkles: Sparkles,
  "train-front": TrainFront,
  "tram-front": TramFront,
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

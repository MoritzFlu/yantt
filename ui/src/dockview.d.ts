// dockview-core 8.x ships its CSS only inside the UMD bundle (injected at load
// time); the ESM build has no styles. We import the UMD bundle, same API.
declare module "dockview-core/dist/dockview-core.js" {
  export * from "dockview-core";
}

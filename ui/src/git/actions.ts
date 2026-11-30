import type { Cmd } from "../gen";
import { dispatch } from "../ipc";
import { gitStore } from "./store";
import { errorText } from "../util/error";

const messageOf = errorText;

/** Sends a git command; returns an error text or null. The reply (the repos' new state) goes to the store. */
export async function runGit(cmd: Cmd): Promise<string | null> {
  try {
    const r = await dispatch(cmd);
    if (r.type === "gitStatus") gitStore().set(r.data.repos);
    return null;
  } catch (e) {
    void gitStore().refresh();
    return messageOf(e);
  }
}

export const gitFetch = (root: string): Promise<string | null> => runGit({ type: "gitFetch", data: { root } });
export const gitPull = (root: string, message: string | null = null): Promise<string | null> => runGit({ type: "gitPull", data: { root, message } });
export const gitPush = (root: string): Promise<string | null> => runGit({ type: "gitPush", data: { root } });
export const gitCommit = (root: string, message: string): Promise<string | null> => runGit({ type: "gitCommit", data: { root, message } });
export const gitEnableBackup = (): Promise<string | null> => runGit({ type: "gitEnableBackup" });
export const gitCompleteMerge = (root: string, message: string): Promise<string | null> => runGit({ type: "gitCompleteMerge", data: { root, message } });
export const gitAbortMerge = (root: string): Promise<string | null> => runGit({ type: "gitAbortMerge", data: { root } });
export const gitInit = (): Promise<string | null> => runGit({ type: "gitInit" });
export const gitSetRemote = (url: string): Promise<string | null> => runGit({ type: "gitSetRemote", data: { url } });
export const gitSetIdentity = (root: string, name: string, email: string): Promise<string | null> => runGit({ type: "gitSetIdentity", data: { root, name, email } });

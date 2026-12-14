import type {
  ExplorerListingRequest,
  ExplorerListingResponse,
  LargestFilesRequest,
  LargestFilesResponse,
  ShowInExplorerRequest,
} from "../../types/explorer";
import { invokeCommand } from "./client";

export interface ExplorerService {
  getExplorerListing(
    request: ExplorerListingRequest,
  ): Promise<ExplorerListingResponse>;
  getLargestFiles?(
    request: LargestFilesRequest,
  ): Promise<LargestFilesResponse>;
  showInExplorer?(request: ShowInExplorerRequest): Promise<void>;
}

export const tauriExplorerApi: ExplorerService = {
  getExplorerListing(
    request: ExplorerListingRequest,
  ): Promise<ExplorerListingResponse> {
    return invokeCommand<ExplorerListingResponse>("get_explorer_listing", {
      request,
    });
  },
  getLargestFiles(
    request: LargestFilesRequest,
  ): Promise<LargestFilesResponse> {
    return invokeCommand<LargestFilesResponse>("get_largest_files", {
      request,
    });
  },
  showInExplorer(request: ShowInExplorerRequest): Promise<void> {
    return invokeCommand<void>("show_in_explorer", {
      request,
    });
  },
};

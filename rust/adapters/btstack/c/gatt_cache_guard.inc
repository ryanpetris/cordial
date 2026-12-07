extern bool cordial_btstack_gatt_stale(uint16_t handle);

// Stop stale transactions before BTstack sends a request, including later pages.
static bool cordial_cancel_stale_request(gatt_client_t *gatt_client){
    if (cordial_btstack_gatt_stale(gatt_client->con_handle)) {
        switch (gatt_client->state) {
            case P_W2_PREPARE_WRITE:
                if (gatt_client->attribute_offset != 0u) {
                    gatt_client->state = P_W2_CANCEL_PREPARED_WRITE;
                    break;
                }
                /* fall through */
            case P_W2_SEND_SERVICE_QUERY:
            case P_W2_SEND_ALL_CHARACTERISTICS_OF_SERVICE_QUERY:
            case P_W2_SEND_ALL_CHARACTERISTIC_DESCRIPTORS_QUERY:
            case P_W2_SEND_READ_CHARACTERISTIC_VALUE_QUERY:
            case P_W2_SEND_READ_BLOB_QUERY:
            case P_W2_SEND_READ_BY_TYPE_REQUEST:
            case P_W2_SEND_WRITE_CHARACTERISTIC_VALUE:
                gatt_client_handle_transaction_complete(gatt_client, ATT_ERROR_UNLIKELY_ERROR);
                return true;
            case P_W2_EXECUTE_PREPARED_WRITE:
                gatt_client->state = P_W2_CANCEL_PREPARED_WRITE;
                break;
            default:
                break;
        }
    }
    return false;
}

void cordial_btstack_cancel_stale(uint16_t handle){
    gatt_client_t *gatt_client = gatt_client_get_context_for_handle(handle);
    if (gatt_client != NULL) cordial_cancel_stale_request(gatt_client);
}

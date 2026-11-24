//! Control-action dispatch helpers for [`SfuRouterBackend`] (`ADR-009`, `WP-23`).

use crate::room::{
    CloseProducerParams, ConnectTransportParams, ConsumeParams, ConsumerTargetParams,
    CreateTransportParams, ProduceParams, SetLayersParams, parse_json_or_default,
    parse_json_required,
};

use super::{SfuControlAction, SfuControlEnvelope, SfuControlOutcome, SfuError, SfuRouterBackend};

impl SfuRouterBackend {
    pub(super) async fn handle_create_transport(
        &self,
        cmd: &SfuControlEnvelope,
    ) -> Result<SfuControlOutcome, SfuError> {
        let params: CreateTransportParams =
            parse_json_or_default(&cmd.json_params, "CREATE_TRANSPORT")?;
        let prepared = {
            let guard = self.lock_registry()?;
            guard.prepare_transport(&cmd.room_id, cmd.user_id)?
        };
        let allocated = self
            .udp_pool
            .allocate_transport(
                &cmd.room_id,
                cmd.user_id,
                prepared.transport_id,
                params.direction,
                prepared.worker_id,
            )
            .await?;

        let commit_res = {
            let mut guard = self.lock_registry()?;
            guard.commit_transport(
                &cmd.room_id,
                cmd.user_id,
                allocated.transport_id,
                allocated.direction,
                allocated.local_addr,
            )
        };
        if commit_res.is_err() {
            self.udp_pool.remove_transport(allocated.transport_id);
        }
        commit_res
    }

    pub(super) fn handle_sync_control(
        &self,
        cmd: &SfuControlEnvelope,
    ) -> Result<SfuControlOutcome, SfuError> {
        match cmd.action {
            SfuControlAction::Join => {
                let mut guard = self.lock_registry()?;
                guard.join_peer(&cmd.room_id, cmd.user_id, cmd.device_id, &cmd.json_params)
            }
            SfuControlAction::ConnectTransport => {
                let params: ConnectTransportParams =
                    parse_json_required(&cmd.json_params, "CONNECT_TRANSPORT")?;
                let mut guard = self.lock_registry()?;
                let (remote, outcome) =
                    guard.connect_transport(&cmd.room_id, cmd.user_id, params)?;
                self.udp_pool
                    .connect_transport(params.transport_id, remote)?;
                Ok(outcome)
            }
            SfuControlAction::Produce => self.handle_produce(cmd),
            SfuControlAction::Consume => self.handle_consume(cmd),
            SfuControlAction::PauseConsumer | SfuControlAction::ResumeConsumer => {
                let paused = matches!(cmd.action, SfuControlAction::PauseConsumer);
                let params: ConsumerTargetParams =
                    parse_json_required(&cmd.json_params, cmd.action.as_str())?;
                let mut guard = self.lock_registry()?;
                let outcome = guard.set_consumer_paused(
                    &cmd.room_id,
                    cmd.user_id,
                    params.consumer_id,
                    paused,
                )?;
                self.udp_pool
                    .set_consumer_paused(params.consumer_id, paused)?;
                Ok(outcome)
            }
            SfuControlAction::SetLayers => self.handle_set_layers(cmd),
            SfuControlAction::Leave => {
                let mut guard = self.lock_registry()?;
                let (drop_routes, outcome) = guard.leave_peer(&cmd.room_id, cmd.user_id)?;
                self.udp_pool
                    .remove_peer_routes(&drop_routes.room_id, drop_routes.user_id);
                Ok(outcome)
            }
            SfuControlAction::CloseProducer => self.handle_close_producer(cmd),
            SfuControlAction::CreateTransport => Err(SfuError::Internal {
                message: "CREATE_TRANSPORT must use async socket binder".to_owned(),
            }),
        }
    }

    fn handle_close_producer(
        &self,
        cmd: &SfuControlEnvelope,
    ) -> Result<SfuControlOutcome, SfuError> {
        let params: CloseProducerParams = parse_json_required(&cmd.json_params, "CLOSE_PRODUCER")?;
        let mut guard = self.lock_registry()?;
        let (producer_id, outcome) = guard.close_producer(&cmd.room_id, cmd.user_id, params)?;
        let _ = self.udp_pool.remove_producer(producer_id);
        Ok(outcome)
    }

    fn handle_produce(&self, cmd: &SfuControlEnvelope) -> Result<SfuControlOutcome, SfuError> {
        let params: ProduceParams = parse_json_required(&cmd.json_params, "PRODUCE")?;
        let mut guard = self.lock_registry()?;
        let (producer_id, ssrc, outcome) =
            guard.register_producer(&cmd.room_id, cmd.user_id, params)?;
        self.udp_pool.register_producer(
            &cmd.room_id,
            cmd.user_id,
            producer_id,
            params.transport_id,
            ssrc,
            params.source_kind,
        )?;
        Ok(outcome)
    }

    fn handle_consume(&self, cmd: &SfuControlEnvelope) -> Result<SfuControlOutcome, SfuError> {
        let params: ConsumeParams = parse_json_required(&cmd.json_params, "CONSUME")?;
        let mut guard = self.lock_registry()?;
        let (consumer_id, layers, outcome) =
            guard.register_consumer(&cmd.room_id, cmd.user_id, params)?;
        self.udp_pool.register_consumer(
            consumer_id,
            params.producer_id,
            params.transport_id,
            layers,
            params.paused,
        )?;
        Ok(outcome)
    }

    fn handle_set_layers(&self, cmd: &SfuControlEnvelope) -> Result<SfuControlOutcome, SfuError> {
        let params: SetLayersParams = parse_json_required(&cmd.json_params, "SET_LAYERS")?;
        let active_speakers = self.udp_pool.elect_active_speakers(&cmd.room_id);
        let mut guard = self.lock_registry()?;
        let producer_user = guard.consumer_producer_user(&cmd.room_id, params.consumer_id)?;
        let is_speaker = active_speakers.iter().any(|s| s.user_id == producer_user);
        let (layers, paused, outcome) =
            guard.set_consumer_layers(&cmd.room_id, cmd.user_id, params, is_speaker)?;
        self.udp_pool
            .set_consumer_layers(params.consumer_id, layers)?;
        self.udp_pool
            .set_consumer_paused(params.consumer_id, paused)?;
        Ok(outcome)
    }
}
